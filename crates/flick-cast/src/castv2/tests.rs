use std::{future::Future, net::Ipv4Addr, sync::Arc};

use futures_util::StreamExt;
use prost::Message;
use rcgen::{CertifiedKey, generate_simple_self_signed};
use rustls::{ServerConfig, crypto};
use tokio::{
    io::{ReadHalf, WriteHalf},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_util::codec::{FramedRead, LengthDelimitedCodec};

use super::transport::HEARTBEAT_INTERVAL;
use super::wire::{self, CONNECTION, CastMessage, HEARTBEAT, MEDIA, PLATFORM, RECEIVER, SENDER};
use super::*;

const APP: &str = "web-4";
const SESSION: &str = "receiver-session";
const MEDIA_ID: u64 = 84;

type Socket = TlsStream<TcpStream>;

struct Mock {
    read: FramedRead<ReadHalf<Socket>, LengthDelimitedCodec>,
    write: WriteHalf<Socket>,
}

impl Mock {
    async fn expect(&mut self, destination: &str, namespace: &str, kind: &str) -> Value {
        let frame = self.read.next().await.unwrap().unwrap();
        let message = CastMessage::decode(frame).unwrap();
        let payload = message.payload().unwrap().unwrap();
        assert_eq!(message.source_id, SENDER);
        assert_eq!(message.destination_id, destination);
        assert_eq!(message.namespace, namespace);
        assert_eq!(payload["type"], kind);
        payload
    }

    async fn send(&mut self, source: &str, namespace: &str, payload: Value) {
        let message = CastMessage::json(source, SENDER, namespace, &payload);
        wire::write_frame(&mut self.write, &message.frame().unwrap())
            .await
            .unwrap();
    }

    async fn join_app(&mut self, already_running: bool) {
        let status = self.expect(PLATFORM, RECEIVER, "GET_STATUS").await;
        self.receiver_status(&status, already_running, 0.5, false)
            .await;

        if !already_running {
            let launch = self.expect(PLATFORM, RECEIVER, "LAUNCH").await;
            assert_eq!(launch["appId"], DEFAULT_APP);
            self.receiver_status(&launch, true, 0.5, false).await;
        }

        self.expect(APP, CONNECTION, "CONNECT").await;
    }

    async fn receiver_status(&mut self, request: &Value, running: bool, level: f64, muted: bool) {
        let applications = if running {
            json!([{
                "appId": DEFAULT_APP,
                "sessionId": SESSION,
                "transportId": APP,
                "displayName": "Default Media Receiver",
                "namespaces": [{"name": MEDIA}],
                "isIdleScreen": false
            }])
        } else {
            json!([])
        };
        self.send(
            PLATFORM,
            RECEIVER,
            json!({
                "type": "RECEIVER_STATUS",
                "requestId": request["requestId"],
                "status": {
                    "applications": applications,
                    "volume": {"level": level, "muted": muted},
                },
            }),
        )
        .await;
    }

    async fn media_status(&mut self, request: &Value, status: Value) {
        self.send(
            APP,
            MEDIA,
            json!({
                "type": "MEDIA_STATUS",
                "requestId": request["requestId"],
                "status": [status],
            }),
        )
        .await;
    }

    async fn command(&mut self, kind: &str, state: &str, position: f64) -> Value {
        let request = self.expect(APP, MEDIA, kind).await;
        assert_eq!(request["mediaSessionId"], MEDIA_ID);
        self.media_status(
            &request,
            json!({
                "mediaSessionId": MEDIA_ID,
                "playerState": state,
                "currentTime": position,
            }),
        )
        .await;
        request
    }
}

async fn mock<F: Future<Output = ()> + Send + 'static>(
    run: impl FnOnce(Mock) -> F + Send + 'static,
) -> (Device, JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(vec!["cast-test.invalid".into()]).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.der().clone()], signing_key.into())
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let handle = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        socket.set_nodelay(true).unwrap();
        let stream = acceptor.accept(socket).await.unwrap();
        let (read, write) = tokio::io::split(stream);
        let mock = Mock {
            read: wire::reader(read),
            write,
        };
        run(mock).await;
    });

    (
        Device {
            id: "loopback".into(),
            name: "Mock Cast receiver".into(),
            model: "Test".into(),
            address,
            capabilities: 0,
        },
        handle,
    )
}

#[tokio::test]
async fn full_cast_session_flow() {
    let (pong, pong_received) = oneshot::channel();
    let (device, server) = mock(move |mut mock| async move {
        mock.expect(PLATFORM, CONNECTION, "CONNECT").await;
        mock.join_app(false).await;
        mock.send(PLATFORM, HEARTBEAT, json!({"type": "PING"}))
            .await;
        mock.expect(PLATFORM, HEARTBEAT, "PONG").await;
        pong.send(()).unwrap();

        let load = mock.expect(APP, MEDIA, "LOAD").await;
        assert_eq!(load["sessionId"], SESSION);
        assert_eq!(
            load["media"],
            json!({
                "contentId": "http://127.0.0.1/video",
                "contentType": "video/mp4",
                "streamType": "BUFFERED",
                "metadata": {
                    "metadataType": 0,
                    "title": "Clip",
                    "subtitle": "Episode 2",
                    "images": [{"url": "http://127.0.0.1/cover"}],
                },
                "tracks": [{
                    "trackId": 9,
                    "type": "TEXT",
                    "subtype": "SUBTITLES",
                    "trackContentId": "http://127.0.0.1/subtitles",
                    "trackContentType": "text/vtt",
                    "name": "English",
                    "language": "en",
                }],
            })
        );
        assert_eq!(load["currentTime"], 12.0);
        assert_eq!(load["autoplay"], false);
        assert_eq!(load["activeTrackIds"], json!([9]));
        mock.media_status(
            &load,
            json!({
                "mediaSessionId": MEDIA_ID,
                "playerState": "PAUSED",
                "currentTime": 12.0,
                "media": {"duration": 130.5},
                "volume": {"level": 1.0, "muted": false},
            }),
        )
        .await;

        mock.command("PLAY", "PLAYING", 12.0).await;
        mock.command("PAUSE", "PAUSED", 13.0).await;
        let seek = mock.command("SEEK", "PAUSED", 64.0).await;
        assert_eq!(seek["currentTime"], 64.0);

        let set_volume = mock.expect(PLATFORM, RECEIVER, "SET_VOLUME").await;
        assert_eq!(set_volume["volume"], json!({"level": 0.25}));
        mock.receiver_status(&set_volume, true, 0.25, false).await;
        let set_muted = mock.expect(PLATFORM, RECEIVER, "SET_VOLUME").await;
        assert_eq!(set_muted["volume"], json!({"muted": true}));
        mock.receiver_status(&set_muted, true, 0.25, true).await;

        let status = mock.expect(PLATFORM, RECEIVER, "GET_STATUS").await;
        mock.receiver_status(&status, true, 0.25, true).await;
        let status = mock.expect(APP, MEDIA, "GET_STATUS").await;
        mock.media_status(
            &status,
            json!({
                "mediaSessionId": MEDIA_ID,
                "playerState": "PAUSED",
                "currentTime": 64.0,
            }),
        )
        .await;

        let stop = mock.expect(APP, MEDIA, "STOP").await;
        assert_eq!(stop["mediaSessionId"], MEDIA_ID);
        mock.media_status(
            &stop,
            json!({
                "mediaSessionId": MEDIA_ID,
                "playerState": "IDLE",
                "idleReason": "CANCELLED",
            }),
        )
        .await;
        let stop = mock.expect(PLATFORM, RECEIVER, "STOP").await;
        assert_eq!(stop["sessionId"], SESSION);
        mock.receiver_status(&stop, false, 0.25, true).await;

        mock.join_app(false).await;
        let load = mock.expect(APP, MEDIA, "LOAD").await;
        mock.media_status(
            &load,
            json!({
                "mediaSessionId": MEDIA_ID + 1,
                "playerState": "BUFFERING",
                "currentTime": 0.0,
            }),
        )
        .await;
        mock.send(
            APP,
            MEDIA,
            json!({
                "type": "MEDIA_STATUS",
                "requestId": 0,
                "status": [{
                    "mediaSessionId": MEDIA_ID + 1,
                    "playerState": "PLAYING",
                    "currentTime": 0.2,
                }],
            }),
        )
        .await;
        mock.expect(APP, CONNECTION, "CLOSE").await;
        mock.expect(PLATFORM, CONNECTION, "CLOSE").await;
    })
    .await;

    let session = CastSession::connect(&device).await.unwrap();
    pong_received.await.unwrap();
    let mut updates = session.subscribe();
    let mut request = LoadRequest::new("http://127.0.0.1/video", "video/mp4");
    request.title = Some("Clip".into());
    request.subtitle = Some("Episode 2".into());
    request.images.push("http://127.0.0.1/cover".into());
    request.current_time = 12.0;
    request.autoplay = false;
    request.tracks.push(TextTrack {
        id: 9,
        url: "http://127.0.0.1/subtitles".into(),
        name: "English".into(),
        language: Some("en".into()),
    });
    request.active_track_ids.push(9);
    let media = session.load(request).await.unwrap();
    assert_eq!(media.player_state, PlayerState::Paused);
    assert_eq!(media.current_time, 12.0);
    assert_eq!(media.media_session_id, MEDIA_ID);
    assert_eq!(media.duration, Some(130.5));

    session.play().await.unwrap();
    assert_eq!(
        updates.borrow().media.as_ref().unwrap().player_state,
        PlayerState::Playing
    );
    session.pause().await.unwrap();
    session.seek(64.0).await.unwrap();
    session.set_volume(0.25).await.unwrap();
    session.set_muted(true).await.unwrap();
    let status = session.status().await.unwrap();
    assert_eq!(
        status.receiver_volume,
        Some(Volume {
            level: Some(0.25),
            muted: Some(true)
        })
    );
    let media = status.media.unwrap();
    assert_eq!(media.player_state, PlayerState::Paused);
    assert_eq!(media.current_time, 64.0);
    assert_eq!(
        media.volume,
        Some(Volume {
            level: Some(1.0),
            muted: Some(false)
        })
    );
    assert_eq!(media.duration, Some(130.5));

    session.stop().await.unwrap();
    assert_eq!(
        updates
            .borrow()
            .media
            .as_ref()
            .unwrap()
            .idle_reason
            .as_deref(),
        Some("CANCELLED")
    );
    session.stop_receiver().await.unwrap();
    assert!(!updates.borrow().app_active);
    assert!(updates.borrow().media.is_none());

    let request = LoadRequest::new("http://127.0.0.1/another", "video/mp4");
    assert_eq!(
        session.load(request).await.unwrap().player_state,
        PlayerState::Buffering
    );
    timeout(
        Duration::from_secs(2),
        updates.wait_for(|state| {
            state
                .media
                .as_ref()
                .is_some_and(|media| media.player_state == PlayerState::Playing)
        }),
    )
    .await
    .unwrap()
    .unwrap();

    session.close().await.unwrap();
    assert!(!updates.borrow().connected);
    assert!(updates.borrow().disconnect_reason.is_none());
    assert!(
        session
            .status()
            .await
            .unwrap_err()
            .to_string()
            .contains("closed")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn matches_out_of_order_replies_by_namespace_and_request_id() {
    let (device, server) = mock(|mut mock| async move {
        mock.expect(PLATFORM, CONNECTION, "CONNECT").await;
        mock.join_app(true).await;

        let first = mock.expect(PLATFORM, RECEIVER, "SET_VOLUME").await;
        let second = mock.expect(PLATFORM, RECEIVER, "SET_VOLUME").await;
        assert_ne!(first["requestId"], second["requestId"]);
        let error = |request: &Value| json!({
            "type": "INVALID_REQUEST", "reason": "TEST_REFUSAL", "requestId": request["requestId"],
        });
        let (volume, mute) = if first["volume"].get("level").is_some() {
            (&first, &second)
        } else {
            (&second, &first)
        };

        // A reply on the wrong namespace must not resolve the outstanding request.
        mock.send(PLATFORM, MEDIA, error(volume)).await;
        for request in [&second, &first] {
            if request == mute {
                mock.send(PLATFORM, RECEIVER, error(request)).await;
            } else {
                mock.receiver_status(request, true, 0.3, false).await;
            }
        }
        mock.expect(APP, CONNECTION, "CLOSE").await;
        mock.expect(PLATFORM, CONNECTION, "CLOSE").await;
    }).await;

    let session = CastSession::connect(&device).await.unwrap();
    let (volume, mute) = tokio::join!(session.set_volume(0.3), session.set_muted(true));
    volume.unwrap();
    assert!(mute.unwrap_err().to_string().contains("TEST_REFUSAL"));
    assert_eq!(
        session.subscribe().borrow().receiver_volume.unwrap().level,
        Some(0.3)
    );
    session.close().await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn unanswered_heartbeat_closes_the_session() {
    let (device, server) = mock(|mut mock| async move {
        mock.expect(PLATFORM, CONNECTION, "CONNECT").await;
        mock.join_app(true).await;

        mock.expect(PLATFORM, HEARTBEAT, "PING").await;
        // Keep TCP open and deliberately omit PONG.
        let end = mock.read.next().await;
        assert!(end.is_none() || end.unwrap().is_err());
    })
    .await;

    let session = CastSession::connect(&device).await.unwrap();
    let mut updates = session.subscribe();
    timeout(
        HEARTBEAT_INTERVAL * 3,
        updates.wait_for(|status| !status.connected),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        session
            .status()
            .await
            .unwrap_err()
            .to_string()
            .contains("heartbeat timed out")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn socket_loss_fails_pending_and_later_requests() {
    let (device, server) = mock(|mut mock| async move {
        mock.expect(PLATFORM, CONNECTION, "CONNECT").await;
        mock.join_app(true).await;
        mock.expect(PLATFORM, RECEIVER, "GET_STATUS").await;
        // Drop TCP without a Cast CLOSE or a status response.
    })
    .await;

    let session = CastSession::connect(&device).await.unwrap();
    let error = session.status().await.unwrap_err().to_string();
    assert!(error.contains("Cast receiver disconnected") || error.contains("read Cast frame"));
    assert_eq!(
        session.set_muted(true).await.unwrap_err().to_string(),
        error
    );
    let updates = session.subscribe();
    let state = updates.borrow();
    assert!(!state.connected);
    assert_eq!(state.disconnect_reason.as_deref(), Some(error.as_str()));
    server.await.unwrap();
}
