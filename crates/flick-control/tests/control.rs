use std::{
    net::{Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};

use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use flick_control::{
    Chapter, ChapterDirection, Command, ControlHandle, ControlOptions, ControlServer, LibraryItem,
    PlaybackState, QueueItem, Status, Track,
};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

const PASSWORD: &str = "loopback:remote-password";

struct Fixture {
    handle: ControlHandle,
    client: Client,
    base: String,
}

impl Fixture {
    async fn start() -> Result<Self> {
        let handle = ControlServer::start(options(PASSWORD)).await?;
        let base = format!("http://{}", handle.local_addr());
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            handle,
            client,
            base,
        })
    }

    fn get(&self, route: &str) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}{route}", self.base))
            .bearer_auth(PASSWORD)
    }

    fn command(&self, command: &Command) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/api/command", self.base))
            .bearer_auth(PASSWORD)
            .json(command)
    }

    async fn json(&self, route: &str) -> Result<Value> {
        Ok(self
            .get(route)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
}

fn options(password: &str) -> ControlOptions {
    ControlOptions {
        bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        password: password.into(),
        name: "Loopback Flick".into(),
    }
}

fn library_fixture() -> Vec<LibraryItem> {
    vec![
        LibraryItem {
            id: "film/one".into(),
            title: "Café Cinema".into(),
            duration: Some(125.5),
        },
        LibraryItem {
            id: "film/two".into(),
            title: "Morning Screening".into(),
            duration: None,
        },
    ]
}

fn queue_fixture() -> Vec<QueueItem> {
    vec![
        QueueItem {
            title: "Café Cinema".into(),
            duration: Some(125.5),
        },
        QueueItem {
            title: "Morning Screening".into(),
            duration: None,
        },
    ]
}

fn playing_fixture() -> Status {
    Status {
        state: PlaybackState::Playing,
        title: "Café Cinema".into(),
        source_kind: Some("local".into()),
        position: 25.5,
        duration: 200.0,
        volume: 100,
        muted: true,
        speed: 1.25,
        fullscreen: true,
        repeat: true,
        shuffle: false,
        loop_file: false,
        queue_index: Some(1),
        audio_tracks: vec![Track {
            id: 1,
            title: "Main audio".into(),
            language: Some("en".into()),
            selected: true,
        }],
        subtitle_tracks: vec![Track {
            id: 5,
            title: "French".into(),
            language: Some("fr".into()),
            selected: false,
        }],
        chapters: vec![Chapter {
            title: "Opening".into(),
            start: 0.0,
        }],
        poster_id: Some("film/one".into()),
        revision: 999,
    }
}

#[tokio::test]
async fn authentication_and_public_health() -> Result<()> {
    let fixture = Fixture::start().await?;
    for route in [
        "/",
        "/api/status",
        "/api/queue",
        "/api/library",
        "/api/poster/one",
        "/requests/status.json",
        "/requests/playlist.json",
        "/missing",
    ] {
        let url = format!("{}{route}", fixture.base);
        let missing = fixture.client.get(&url).send().await?;
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED, "{route}");
        assert_eq!(
            missing.headers()[header::WWW_AUTHENTICATE],
            "Basic realm=\"Flick\""
        );
        assert_eq!(
            missing.json::<Value>().await?["error"],
            "Invalid or missing password"
        );
        let wrong = fixture.client.get(url).bearer_auth("wrong").send().await?;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED, "{route}");
        assert!(
            !wrong
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        );
    }

    let unauthorized_write = fixture
        .client
        .post(format!("{}/api/command", fixture.base))
        .json(&Command::Stop)
        .send()
        .await?;
    assert_eq!(unauthorized_write.status(), StatusCode::UNAUTHORIZED);

    let status = fixture.client.get(format!("{}/api/status", fixture.base));
    let wrong_basic = fixture
        .client
        .get(format!("{}/api/status", fixture.base))
        .basic_auth("", Some("wrong"))
        .send()
        .await?;
    assert_eq!(wrong_basic.status(), StatusCode::UNAUTHORIZED);
    let basic = status
        .basic_auth("any username", Some(PASSWORD))
        .send()
        .await?;
    assert_eq!(basic.status(), StatusCode::OK);
    assert_eq!(
        fixture.get("/api/status").send().await?.status(),
        StatusCode::OK
    );

    let health = fixture
        .client
        .get(format!("{}/health", fixture.base))
        .send()
        .await?;
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(health.text().await?, "ok");
    Ok(())
}

#[tokio::test]
async fn empty_password_is_rejected() {
    let error = ControlServer::start(options(""))
        .await
        .err()
        .expect("empty password accepted");
    assert!(error.to_string().contains("must not be empty"));
}

#[tokio::test]
async fn snapshots_and_library_search() -> Result<()> {
    let fixture = Fixture::start().await?;
    let initial = fixture.json("/api/status").await?;
    assert_eq!(initial["state"], "stopped");
    assert_eq!(initial["revision"], 0);
    let mut status = playing_fixture();
    fixture.handle.set_status(status.clone());
    fixture.handle.set_queue(queue_fixture());
    fixture.handle.set_library(library_fixture());

    let data = fixture.json("/api/status").await?;
    assert_eq!(data["name"], "Loopback Flick");
    assert_eq!(data["revision"], 3);
    assert_eq!(data["queue_revision"], 2);
    assert_eq!(data["library_revision"], 3);
    assert_eq!(data["poster_revision"], 0);
    status.revision = 3;
    assert_eq!(serde_json::from_value::<Status>(data)?, status);

    let data = fixture.json("/api/queue").await?;
    assert_eq!(data, json!(queue_fixture()));
    assert_eq!(
        fixture.json("/api/library").await?,
        json!(library_fixture())
    );
    assert_eq!(
        fixture.json("/api/library?q=CAF%C3%89").await?,
        json!([library_fixture()[0]])
    );
    assert_eq!(fixture.json("/api/library?q=unmatched").await?, json!([]));
    Ok(())
}

#[tokio::test]
async fn json_commands_arrive_in_order() -> Result<()> {
    let mut fixture = Fixture::start().await?;
    let commands = [
        Command::TogglePause,
        Command::Play,
        Command::Pause,
        Command::Stop,
        Command::Seek(52.5),
        Command::SeekRelative(-10.0),
        Command::SetVolume(200),
        Command::Mute(true),
        Command::Next,
        Command::Previous,
        Command::PlayQueueIndex(1),
        Command::PlayLibraryItem("film/one".into()),
        Command::SetSpeed(1.25),
        Command::ToggleFullscreen,
        Command::SelectAudio(Some(3)),
        Command::SelectSubtitle(None),
        Command::SetRepeat(true),
        Command::SetShuffle(true),
        Command::SetLoop(false),
        Command::Chapter(ChapterDirection::Previous),
        Command::Enqueue("film/two".into()),
    ];
    for command in &commands {
        let response = fixture.command(command).send().await?;
        assert_eq!(response.status(), StatusCode::ACCEPTED, "{command:?}");
        assert_eq!(response.json::<Value>().await?, json!({"accepted": true}));
    }
    for command in commands {
        assert_eq!(fixture.handle.try_recv(), Some(command));
    }
    assert_eq!(fixture.handle.try_recv(), None);
    Ok(())
}

#[tokio::test]
async fn errors_and_command_backpressure() -> Result<()> {
    let mut fixture = Fixture::start().await?;
    let url = format!("{}/api/command", fixture.base);
    for (content_type, body, expected) in [
        ("text/plain", "bad", StatusCode::UNSUPPORTED_MEDIA_TYPE),
        ("application/json", "{", StatusCode::BAD_REQUEST),
        (
            "application/json",
            r#"{"command":"missing"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "application/json",
            r#"{"command":"seek","value":-1}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "application/json",
            r#"{"command":"set_speed","value":0}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "application/json",
            r#"{"command":"set_volume","value":201}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "application/json",
            r#"{"command":"enqueue","value":""}"#,
            StatusCode::BAD_REQUEST,
        ),
        (
            "application/json",
            &" ".repeat(4097),
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        let response = fixture
            .client
            .post(&url)
            .bearer_auth(PASSWORD)
            .header(header::CONTENT_TYPE, content_type)
            .body(body.to_owned())
            .send()
            .await?;
        assert_eq!(response.status(), expected);
        assert!(response.json::<Value>().await?["error"].is_string());
    }
    let wrong_method = fixture.get("/api/command").send().await?;
    assert_eq!(wrong_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(wrong_method.json::<Value>().await?["error"].is_string());
    let cross_origin = fixture
        .command(&Command::Stop)
        .header("sec-fetch-site", "cross-site")
        .send()
        .await?;
    assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);
    assert_eq!(fixture.handle.try_recv(), None);

    for _ in 0..64 {
        assert_eq!(
            fixture.command(&Command::Pause).send().await?.status(),
            StatusCode::ACCEPTED
        );
    }
    let response = fixture.command(&Command::Pause).send().await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await?["error"],
        "Command queue is full"
    );
    assert_eq!(fixture.handle.try_recv(), Some(Command::Pause));
    assert_eq!(
        fixture.command(&Command::Play).send().await?.status(),
        StatusCode::ACCEPTED
    );
    for _ in 0..63 {
        assert_eq!(fixture.handle.try_recv(), Some(Command::Pause));
    }
    assert_eq!(fixture.handle.try_recv(), Some(Command::Play));
    Ok(())
}

#[tokio::test]
async fn long_poll_wakes_on_update_and_times_out_at_the_same_revision() -> Result<()> {
    let fixture = Fixture::start().await?;
    let mut waiting = Box::pin(fixture.get("/api/status?since=0&wait=25").send());
    assert!(
        tokio::time::timeout(Duration::from_millis(80), &mut waiting)
            .await
            .is_err()
    );
    fixture.handle.set_status(playing_fixture());
    let data: Value = tokio::time::timeout(Duration::from_secs(2), waiting)
        .await??
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(data["revision"], 1);
    assert_eq!(data["state"], "playing");

    let stale = tokio::time::timeout(
        Duration::from_secs(2),
        fixture.json("/api/status?since=0&wait=25"),
    )
    .await??;
    assert_eq!(stale["revision"], 1);
    let future = tokio::time::timeout(
        Duration::from_secs(2),
        fixture.json("/api/status?since=99&wait=25"),
    )
    .await??;
    assert_eq!(future["revision"], 1);

    let start = Instant::now();
    let timed_out = fixture.json("/api/status?since=1&wait=1").await?;
    assert_eq!(timed_out["revision"], 1);
    assert!(start.elapsed() >= Duration::from_secs(1));
    Ok(())
}

#[tokio::test]
async fn each_vlc_command_maps_to_a_player_command() -> Result<()> {
    let mut fixture = Fixture::start().await?;
    fixture.handle.set_status(playing_fixture());
    let vlc = [
        ("pl_pause", Command::TogglePause),
        ("pl_forcepause", Command::Pause),
        ("pl_forceresume", Command::Play),
        ("pl_play", Command::Play),
        ("pl_play&id=1", Command::PlayQueueIndex(1)),
        ("pl_stop", Command::Stop),
        ("pl_next", Command::Next),
        ("pl_previous", Command::Previous),
        ("seek&val=42", Command::Seek(42.0)),
        ("seek&val=42.5", Command::Seek(42.5)),
        ("seek&val=%2B10", Command::SeekRelative(10.0)),
        ("seek&val=+10", Command::SeekRelative(10.0)),
        ("seek&val=-10", Command::SeekRelative(-10.0)),
        ("seek&val=50%25", Command::Seek(100.0)),
        ("seek&val=-10%25", Command::SeekRelative(-20.0)),
        ("seek&val=1h2m3s", Command::Seek(3723.0)),
        ("seek&val=%2B1H%3A2M%3A3S", Command::SeekRelative(3723.0)),
        ("volume&val=0", Command::SetVolume(0)),
        ("volume&val=256", Command::SetVolume(100)),
        ("volume&val=512", Command::SetVolume(200)),
        ("volume&val=%2B128", Command::SetVolume(150)),
        ("volume&val=+128", Command::SetVolume(150)),
        ("volume&val=-128", Command::SetVolume(50)),
        ("volume&val=75%25", Command::SetVolume(75)),
        ("volume&val=%2B10%25", Command::SetVolume(110)),
        ("volume&val=-10%25", Command::SetVolume(90)),
        ("volume&val=%2B512", Command::SetVolume(200)),
        ("volume&val=-512", Command::SetVolume(0)),
        ("fullscreen", Command::ToggleFullscreen),
        ("rate&val=1.5", Command::SetSpeed(1.5)),
        ("audio_track&val=4", Command::SelectAudio(Some(4))),
        ("audio_track&val=-1", Command::SelectAudio(None)),
        ("subtitle_track&val=5", Command::SelectSubtitle(Some(5))),
        ("subtitle_track&val=-1", Command::SelectSubtitle(None)),
        ("pl_random", Command::SetShuffle(true)),
        ("pl_loop", Command::SetRepeat(false)),
        ("pl_repeat", Command::SetLoop(true)),
    ];
    for (query, command) in vlc {
        let response = fixture
            .client
            .get(format!(
                "{}/requests/status.json?command={query}",
                fixture.base
            ))
            .basic_auth("", Some(PASSWORD))
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::OK, "{query}");
        assert_eq!(response.json::<Value>().await?["state"], "playing");
        assert_eq!(fixture.handle.try_recv(), Some(command), "{query}");
    }

    for query in [
        "missing",
        "pl_play&id=-1",
        "seek",
        "seek&val=NaN",
        "seek&val=1.2d",
        "seek&val=1m2h",
        "seek&val=1e999",
        "volume&val=inf",
        "rate&val=0",
        "audio_track&val=-2",
        "subtitle_track&val=invalid",
    ] {
        let response = fixture
            .get(&format!("/requests/status.json?command={query}"))
            .send()
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
        assert!(response.json::<Value>().await?["error"].is_string());
    }
    let cross_origin = fixture
        .get("/requests/status.json?command=pl_stop")
        .header("sec-fetch-site", "same-site")
        .send()
        .await?;
    assert_eq!(cross_origin.status(), StatusCode::FORBIDDEN);
    let head = fixture
        .client
        .head(format!(
            "{}/requests/status.json?command=pl_stop",
            fixture.base
        ))
        .basic_auth("", Some(PASSWORD))
        .send()
        .await?;
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(fixture.handle.try_recv(), None);
    Ok(())
}

#[tokio::test]
async fn vlc_status_and_playlist_shape() -> Result<()> {
    let fixture = Fixture::start().await?;
    let stopped = fixture.json("/requests/status.json").await?;
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["currentplid"], -1);
    let mut playing = playing_fixture();
    playing.state = PlaybackState::Buffering;
    fixture.handle.set_status(playing);
    fixture.handle.set_queue(queue_fixture());

    let status = fixture.json("/requests/status.json").await?;
    assert_eq!(
        status,
        json!({
            "state": "playing",
            "time": 25,
            "length": 200,
            "position": 0.1275,
            "volume": 256,
            "fullscreen": true,
            "random": false,
            "loop": true,
            "repeat": false,
            "rate": 1.25,
            "currentplid": 1,
            "information": {"category": {"meta": {"title": "Café Cinema", "filename": "Café Cinema"}}},
        })
    );

    let playlist = fixture.json("/requests/playlist.json").await?;
    let node = &playlist["children"][0];
    assert_eq!(node["name"], "Playlist");
    assert_eq!(node["type"], "node");
    assert_eq!(
        node["children"],
        json!([
            {"type": "leaf", "id": "0", "name": "Café Cinema", "duration": 125, "uri": "flick://queue/0"},
            {"type": "leaf", "id": "1", "name": "Morning Screening", "duration": -1, "uri": "flick://queue/1", "current": "current"},
        ])
    );
    Ok(())
}

#[tokio::test]
async fn poster_bytes_and_missing_poster() -> Result<()> {
    let fixture = Fixture::start().await?;
    let png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a9ngAAAAASUVORK5CYII=")?;
    let path = "/api/poster/film%2Fone";
    let missing = fixture.get(path).send().await?;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(missing.json::<Value>().await?["error"], "Poster not found");
    fixture.handle.set_poster("film/one", png.clone());
    let response = fixture.get(path).send().await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(response.bytes().await?.as_ref(), png);
    assert_eq!(fixture.json("/api/status").await?["poster_revision"], 1);
    fixture.handle.set_poster("film/one", Vec::new());
    assert_eq!(
        fixture.get(path).send().await?.status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}

#[tokio::test]
async fn page_and_password_prompt_are_html() -> Result<()> {
    let fixture = Fixture::start().await?;
    let page = fixture.get("/").send().await?;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(
        page.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert!(page.headers().contains_key(header::CONTENT_SECURITY_POLICY));
    let body = page.text().await?;
    for expected in [
        "Flick Remote",
        "Remote password",
        "sessionStorage",
        "/api/status?since=",
        "Bearer ",
    ] {
        assert!(body.contains(expected));
    }
    let prompt = fixture
        .client
        .get(&fixture.base)
        .header(header::ACCEPT, "text/html")
        .send()
        .await?;
    assert_eq!(prompt.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        prompt.headers()[header::CONTENT_TYPE],
        "text/html; charset=utf-8"
    );
    assert!(!prompt.headers().contains_key(header::WWW_AUTHENTICATE));
    assert!(prompt.text().await?.contains("Remote password"));
    Ok(())
}

#[tokio::test]
async fn shutdown_cancels_waits_and_releases_the_port() -> Result<()> {
    let fixture = Fixture::start().await?;
    let addr = fixture.handle.local_addr();
    let mut incomplete = tokio::net::TcpStream::connect(addr).await?;
    let partial_request = format!(
        "POST /api/command HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {PASSWORD}\r\nContent-Type: application/json\r\nContent-Length: 30\r\n\r\n{{",
    );
    incomplete.write_all(partial_request.as_bytes()).await?;
    let mut waiting = Box::pin(fixture.get("/api/status?since=0&wait=25").send());
    assert!(
        tokio::time::timeout(Duration::from_millis(80), &mut waiting)
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(2), fixture.handle.shutdown()).await??;
    let rebound = tokio::net::TcpListener::bind(addr).await?;
    assert_eq!(rebound.local_addr()?, addr);
    let response = waiting.await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}
