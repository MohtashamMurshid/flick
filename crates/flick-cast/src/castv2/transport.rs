use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use prost::Message;
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{self, WebPkiSupportedAlgorithms},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncWriteExt, ReadHalf, WriteHalf},
    net::TcpStream,
    sync::{mpsc, oneshot, watch},
    time::{Instant, MissedTickBehavior, interval_at, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};
use tokio_util::codec::{FramedRead, LengthDelimitedCodec};

use super::wire::{self, CONNECTION, CastMessage, HEARTBEAT, MEDIA, PLATFORM, RECEIVER, SENDER};
use super::{CastStatus, DEFAULT_APP, MediaStatus, PlayerState, Volume};

pub(super) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PENDING: usize = 32;

type Socket = TlsStream<TcpStream>;
type Response<T> = oneshot::Sender<Result<T>>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) struct App {
    app_id: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    transport_id: String,
}

#[derive(Deserialize)]
pub(super) struct ReceiverStatus {
    #[serde(default)]
    applications: Vec<App>,
    volume: Option<Volume>,
}

impl ReceiverStatus {
    pub(super) fn default_app(&self) -> Option<&App> {
        self.applications.iter().find(|app| {
            app.app_id == DEFAULT_APP && !app.session_id.is_empty() && !app.transport_id.is_empty()
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaReport {
    media_session_id: u64,
    player_state: Option<PlayerState>,
    idle_reason: Option<String>,
    current_time: Option<f64>,
    media: Option<MediaInfo>,
    volume: Option<Volume>,
}

#[derive(Deserialize)]
struct MediaInfo {
    duration: Option<f64>,
}

impl MediaReport {
    fn into_status(self, previous: Option<&MediaStatus>) -> MediaStatus {
        let same = previous.filter(|status| status.media_session_id == self.media_session_id);
        MediaStatus {
            media_session_id: self.media_session_id,
            player_state: self
                .player_state
                .or_else(|| same.map(|status| status.player_state))
                .unwrap_or_default(),
            idle_reason: self.idle_reason,
            current_time: self
                .current_time
                .or_else(|| same.map(|status| status.current_time))
                .unwrap_or_default(),
            duration: self
                .media
                .and_then(|media| media.duration)
                .or_else(|| same.and_then(|status| status.duration)),
            volume: self
                .volume
                .or_else(|| same.and_then(|status| status.volume)),
        }
    }
}

pub(super) enum Operation {
    Receiver(Value),
    Media(Value),
    StopReceiver,
}

pub(super) enum Reply {
    Receiver(ReceiverStatus),
    Media(Option<MediaStatus>),
}

pub(super) enum Command {
    Request(Operation, Response<Reply>),
    ConnectApp(App, Response<()>),
    Close(Response<()>),
}

struct Pending {
    source: String,
    namespace: &'static str,
    response: Response<Reply>,
}

pub(super) async fn start(
    address: SocketAddr,
) -> Result<(mpsc::Sender<Command>, watch::Receiver<CastStatus>)> {
    let socket = timeout(HANDSHAKE_TIMEOUT, connect_tls(address))
        .await
        .context("Cast TCP/TLS connection timed out")??;
    let (read, write) = tokio::io::split(socket);
    let (commands, receive) = mpsc::channel(MAX_PENDING);
    let (status, updates) = watch::channel(CastStatus {
        connected: true,
        ..CastStatus::default()
    });
    let mut worker = Worker {
        read: wire::reader(read),
        write,
        commands: receive,
        status,
        next_request_id: 1,
        pending: HashMap::new(),
        available_app: None,
        app: None,
        unanswered_ping: false,
    };
    tokio::spawn(async move {
        let result = worker.run().await;
        if worker.status.borrow().connected {
            worker.mark_disconnected(result.as_ref().err());
        }
    });
    Ok((commands, updates))
}

async fn connect_tls(address: SocketAddr) -> Result<Socket> {
    let provider = crypto::ring::default_provider();
    let verifier = CastCertificate(provider.signature_verification_algorithms);
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let tcp = TcpStream::connect(address)
        .await
        .context("open Cast TCP connection")?;
    tcp.set_nodelay(true)?;
    TlsConnector::from(Arc::new(config))
        .connect(ServerName::IpAddress(address.ip().into()), tcp)
        .await
        .context("perform Cast TLS handshake")
}

// Cast endpoints do not present a publicly trusted chain for their LAN IP.
// Keep rustls's normal handshake signature checks to prove key possession.
#[derive(Debug)]
struct CastCertificate(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for CastCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        crypto::verify_tls12_signature(message, cert, signature, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        crypto::verify_tls13_signature(message, cert, signature, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

struct Worker {
    read: FramedRead<ReadHalf<Socket>, LengthDelimitedCodec>,
    write: WriteHalf<Socket>,
    commands: mpsc::Receiver<Command>,
    status: watch::Sender<CastStatus>,
    next_request_id: u32,
    pending: HashMap<u32, Pending>,
    available_app: Option<App>,
    app: Option<App>,
    unanswered_ping: bool,
}

impl Worker {
    async fn run(&mut self) -> Result<()> {
        self.send(PLATFORM, CONNECTION, &json!({"type": "CONNECT"}))
            .await?;
        let mut heartbeat = interval_at(Instant::now() + HEARTBEAT_INTERVAL, HEARTBEAT_INTERVAL);
        heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                frame = self.read.next() => {
                    let frame = frame.context("Cast receiver disconnected")?.context("read Cast frame")?;
                    let message = CastMessage::decode(frame).context("decode Cast protobuf message")?;
                    self.handle_message(message).await?;
                }
                command = self.commands.recv() => match command {
                    Some(Command::Request(operation, reply)) => self.request(operation, reply).await?,
                    Some(Command::ConnectApp(app, reply)) => {
                        if self.available_app.as_ref() == Some(&app) {
                            self.send(&app.transport_id, CONNECTION, &json!({"type": "CONNECT"})).await?;
                            self.app = Some(app);
                            self.status.send_modify(|status| status.app_active = true);
                            let _ = reply.send(Ok(()));
                        } else {
                            let _ = reply.send(Err(anyhow::anyhow!("Cast receiver app changed before connecting")));
                        }
                    }
                    Some(Command::Close(reply)) => {
                        let result = self.close().await;
                        self.mark_disconnected(result.as_ref().err());
                        let _ = reply.send(result);
                        return Ok(());
                    }
                    None => return Ok(()),
                },
                _ = heartbeat.tick() => {
                    ensure!(!self.unanswered_ping, "Cast heartbeat timed out waiting for PONG");
                    self.send(PLATFORM, HEARTBEAT, &json!({"type": "PING"})).await?;
                    self.unanswered_ping = true;
                }
            }
        }
    }

    async fn request(&mut self, operation: Operation, response: Response<Reply>) -> Result<()> {
        self.pending
            .retain(|_, pending| !pending.response.is_closed());
        if response.is_closed() {
            return Ok(());
        }
        if self.pending.len() >= MAX_PENDING {
            let _ = response.send(Err(anyhow::anyhow!("too many pending Cast requests")));
            return Ok(());
        }
        let (destination, namespace, mut payload) = match self.prepare_request(operation) {
            Ok(request) => request,
            Err(error) => {
                let _ = response.send(Err(error));
                return Ok(());
            }
        };
        let mut request_id = self.next_request_id;
        while self.pending.contains_key(&request_id) {
            request_id = next_request_id(request_id);
        }
        self.next_request_id = next_request_id(request_id);
        payload["requestId"] = json!(request_id);

        let frame = match CastMessage::json(SENDER, &destination, namespace, &payload).frame() {
            Ok(frame) => frame,
            Err(error) => {
                let _ = response.send(Err(error));
                return Ok(());
            }
        };
        self.pending.insert(
            request_id,
            Pending {
                source: destination,
                namespace,
                response,
            },
        );
        self.write(&frame).await
    }

    fn prepare_request(&self, operation: Operation) -> Result<(String, &'static str, Value)> {
        match operation {
            Operation::Receiver(payload) => Ok((PLATFORM.to_owned(), RECEIVER, payload)),
            Operation::StopReceiver => {
                let app = self
                    .app
                    .as_ref()
                    .context("Cast receiver app is not connected")?;
                Ok((
                    PLATFORM.to_owned(),
                    RECEIVER,
                    json!({"type": "STOP", "sessionId": app.session_id}),
                ))
            }
            Operation::Media(mut payload) => {
                let app = self
                    .app
                    .as_ref()
                    .context("Cast receiver app is not connected")?;
                match payload["type"].as_str() {
                    Some("LOAD") => payload["sessionId"] = json!(app.session_id),
                    Some("GET_STATUS") => {}
                    _ => {
                        let status = self.status.borrow();
                        let media = status
                            .media
                            .as_ref()
                            .context("no active Cast media session")?;
                        payload["mediaSessionId"] = json!(media.media_session_id);
                    }
                }
                Ok((app.transport_id.clone(), MEDIA, payload))
            }
        }
    }

    async fn handle_message(&mut self, message: CastMessage) -> Result<()> {
        if message.destination_id != SENDER && message.destination_id != "*" {
            return Ok(());
        }
        let namespace = message.namespace.as_str();
        if !matches!(namespace, CONNECTION | HEARTBEAT | RECEIVER | MEDIA) {
            return Ok(());
        }
        let from_platform = message.source_id == PLATFORM;
        let from_app = self
            .app
            .as_ref()
            .is_some_and(|app| message.source_id == app.transport_id);
        if !from_platform && !from_app {
            return Ok(());
        }
        let Some(payload) = message.payload()? else {
            return Ok(());
        };
        let kind = payload["type"].as_str().unwrap_or_default();
        match (namespace, kind) {
            (HEARTBEAT, "PING") => {
                self.send(&message.source_id, HEARTBEAT, &json!({"type": "PONG"}))
                    .await?
            }
            (HEARTBEAT, "PONG") if from_platform => self.unanswered_ping = false,
            (CONNECTION, "CLOSE") if from_platform => bail!("Cast receiver closed the connection"),
            (CONNECTION, "CLOSE") => self.detach_app(),
            (RECEIVER, "RECEIVER_STATUS") if from_platform => {
                let result = self
                    .receiver_status(payload["status"].clone())
                    .map(Reply::Receiver);
                self.complete_request(&message, &payload, result);
            }
            (MEDIA, "MEDIA_STATUS") if from_app => {
                let result = self
                    .media_status(payload["status"].clone())
                    .map(Reply::Media);
                self.complete_request(&message, &payload, result);
            }
            (
                RECEIVER | MEDIA,
                "INVALID_REQUEST"
                | "INVALID_PLAYER_STATE"
                | "LOAD_FAILED"
                | "LOAD_CANCELLED"
                | "LAUNCH_ERROR"
                | "ERROR",
            ) => {
                let reason = payload["reason"].as_str();
                let error = match reason {
                    Some(reason) => anyhow::anyhow!("Cast receiver returned {kind}: {reason}"),
                    None => anyhow::anyhow!("Cast receiver returned {kind}"),
                };
                self.complete_request(&message, &payload, Err(error));
            }
            _ => {}
        }
        Ok(())
    }

    fn receiver_status(&mut self, value: Value) -> Result<ReceiverStatus> {
        let receiver: ReceiverStatus =
            serde_json::from_value(value).context("decode Cast receiver status")?;
        self.available_app = receiver.default_app().cloned();
        if self.app.is_some() && self.app != self.available_app {
            self.detach_app();
        }
        if let Some(volume) = receiver.volume {
            self.status.send_if_modified(|status| {
                let last = status.receiver_volume.unwrap_or_default();
                let volume = Some(Volume {
                    level: volume.level.or(last.level),
                    muted: volume.muted.or(last.muted),
                });
                if status.receiver_volume == volume {
                    return false;
                }
                status.receiver_volume = volume;
                true
            });
        }
        Ok(receiver)
    }

    fn media_status(&self, value: Value) -> Result<Option<MediaStatus>> {
        let reports: Vec<MediaReport> =
            serde_json::from_value(value).context("decode Cast media status")?;
        let media = reports
            .into_iter()
            .next()
            .map(|report| report.into_status(self.status.borrow().media.as_ref()));
        self.status.send_if_modified(|status| {
            if status.media == media {
                return false;
            }
            status.media.clone_from(&media);
            true
        });
        Ok(media)
    }

    fn complete_request(&mut self, message: &CastMessage, payload: &Value, reply: Result<Reply>) {
        let Some(request_id) = payload["requestId"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
        else {
            return;
        };
        if let std::collections::hash_map::Entry::Occupied(entry) = self.pending.entry(request_id)
            && entry.get().source == message.source_id
            && entry.get().namespace == message.namespace
        {
            let _ = entry.remove().response.send(reply);
        }
    }

    fn detach_app(&mut self) {
        self.app = None;
        self.status.send_modify(|status| {
            status.app_active = false;
            status.media = None;
        });
        for (_, pending) in self
            .pending
            .extract_if(|_, pending| pending.namespace == MEDIA)
        {
            let _ = pending
                .response
                .send(Err(anyhow::anyhow!("Cast receiver app disconnected")));
        }
    }

    async fn send(&mut self, destination: &str, namespace: &str, payload: &Value) -> Result<()> {
        let frame = CastMessage::json(SENDER, destination, namespace, payload).frame()?;
        self.write(&frame).await
    }

    async fn write(&mut self, frame: &[u8]) -> Result<()> {
        timeout(WRITE_TIMEOUT, wire::write_frame(&mut self.write, frame))
            .await
            .context("Cast socket write timed out")?
    }

    async fn close(&mut self) -> Result<()> {
        let close = json!({"type": "CLOSE"});
        if let Some(app) = self.app.take() {
            self.send(&app.transport_id, CONNECTION, &close).await?;
        }
        self.send(PLATFORM, CONNECTION, &close).await?;
        timeout(WRITE_TIMEOUT, self.write.shutdown())
            .await
            .context("Cast TLS shutdown timed out")??;
        Ok(())
    }

    fn mark_disconnected(&self, error: Option<&anyhow::Error>) {
        self.status.send_modify(|status| {
            status.connected = false;
            status.app_active = false;
            status.disconnect_reason = error.map(|error| format!("{error:#}"));
        });
    }
}

fn next_request_id(id: u32) -> u32 {
    // Keep IDs in the positive range of Cast's signed requestId.
    if id == i32::MAX as u32 { 1 } else { id + 1 }
}
