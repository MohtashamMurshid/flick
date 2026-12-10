//! The remote library server on loopback, with generated fixtures in
//! temporary folders. Nothing here reaches beyond 127.0.0.1.

use anyhow::{Context, Result, ensure};
use flick_remote::{
    auth,
    protocol::{self, ErrorBody, Library, Pairing, Progress, Quality, SubtitleFile, paths},
    server::{Server, ServerConfig, Sources},
};
use reqwest::{StatusCode, header};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
use tokio::time::timeout;

const DEADLINE: Duration = Duration::from_secs(30);

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
const VIDEO_SIZE: usize = 4 * 1024 * 1024 + 123;

/// Bytes that differ at every offset in a 251-byte cycle, so a misplaced
/// range is visible.
fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

struct Fixture {
    _root: TempDir,
    media: PathBuf,
    state: PathBuf,
    token: String,
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let media = root.path().join("media");
        let show = media.join("The Show").join("Season 1");
        std::fs::create_dir_all(&show)?;
        std::fs::write(media.join("Film.mp4"), pattern(VIDEO_SIZE))?;
        std::fs::write(
            media.join("Film.en.srt"),
            b"1\n00:00:01,000 --> 00:00:02,000\nHi\n",
        )?;
        std::fs::write(
            media.join("Film.srt"),
            b"1\n00:00:01,000 --> 00:00:02,000\nHey\n",
        )?;
        std::fs::write(media.join("notes.txt"), b"not a video")?;
        std::fs::write(show.join("The.Show.S01E02.mkv"), pattern(2048))?;
        let state = root.path().join("state");
        let token = auth::load_or_create_token(&state, false)?;
        Ok(Self {
            media,
            state,
            token,
            _root: root,
        })
    }

    fn config(&self, sources: Sources) -> ServerConfig {
        ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            token: self.token.clone(),
            name: "Test Mini".into(),
            sources,
            poster_cache: None,
            state_dir: self.state.clone(),
            // A path that is not FFmpeg keeps the test off the real one.
            ffmpeg: Some(self.state.join("no-ffmpeg")),
            max_transcodes: 2,
            transfers: None,
            pairing: None,
            advertise_hardware: true,
            web: None,
            https: None,
        }
    }

    async fn start(&self) -> Result<Running> {
        self.start_with(Sources::Folders(vec![self.media.clone()]))
            .await
    }

    async fn start_with(&self, sources: Sources) -> Result<Running> {
        let server = Server::start(self.config(sources)).await?;
        Ok(Running {
            base: format!("http://{}", server.addr()),
            token: self.token.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(20))
                .build()?,
            server,
        })
    }
}

struct Running {
    server: Server,
    base: String,
    token: String,
    client: reqwest::Client,
}

impl Running {
    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, path)
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .header(header::AUTHORIZATION, protocol::bearer(&self.token))
    }

    async fn library(&self) -> Result<Library> {
        let response = self.get(&paths::library()).send().await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        Ok(response.json().await?)
    }

    async fn film_id(&self) -> Result<String> {
        Ok(self
            .library()
            .await?
            .videos
            .into_iter()
            .find(|v| v.file_name == "Film.mp4")
            .context("Film.mp4 is listed")?
            .id)
    }
}

/// Equal apart from the revision the server assigns on each accepted save.
fn same_progress(got: &Progress, want: &Progress) -> bool {
    got.position == want.position
        && got.duration == want.duration
        && got.finished == want.finished
        && got.updated == want.updated
}

async fn error_message(response: reqwest::Response) -> Result<String> {
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    ensure!(
        content_type.starts_with("application/json"),
        "error is JSON: {content_type}"
    );
    Ok(response.json::<ErrorBody>().await?.message)
}

fn header_value(response: &reqwest::Response, name: header::HeaderName) -> String {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_without_the_token_are_refused() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let url = format!("{}{}", running.base, paths::library());
        for (authorization, label) in [
            (None, "missing"),
            (Some(protocol::bearer(&auth::generate_token())), "wrong"),
            (Some(format!("Basic {}", running.token)), "wrong scheme"),
            (Some("Bearer ".to_owned()), "empty"),
        ] {
            let mut request = running.client.get(&url);
            if let Some(value) = authorization {
                request = request.header(header::AUTHORIZATION, value);
            }
            let response = request.send().await?;
            ensure!(
                response.status() == StatusCode::UNAUTHORIZED,
                "{label}: {}",
                response.status()
            );
            ensure!(header_value(&response, header::WWW_AUTHENTICATE) == "Bearer");
            ensure!(!error_message(response).await?.is_empty());
        }
        // Unknown routes and media are behind the token too.
        for path in ["/nowhere", &paths::media(&"a".repeat(40))] {
            let response = running
                .client
                .get(format!("{}{path}", running.base))
                .send()
                .await?;
            ensure!(response.status() == StatusCode::UNAUTHORIZED, "{path}");
        }
        let response = running.get("/nowhere").send().await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);
        error_message(response).await?;
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unknown_ids_are_not_found() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let unknown = "0".repeat(40);
        for path in [
            paths::media(&unknown),
            paths::media("not-an-id"),
            paths::media("..%2F..%2Fetc%2Fpasswd"),
            paths::poster(&unknown),
            paths::subtitles(&unknown),
            paths::subtitle(&unknown, 0),
            paths::hash(&unknown),
            paths::progress(&unknown),
        ] {
            let response = running.get(&path).send().await?;
            ensure!(
                response.status() == StatusCode::NOT_FOUND,
                "{path}: {}",
                response.status()
            );
            error_message(response).await?;
        }
        let response = running
            .request(reqwest::Method::DELETE, &paths::library())
            .send()
            .await?;
        ensure!(response.status() == StatusCode::METHOD_NOT_ALLOWED);
        error_message(response).await?;
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listing_describes_videos_with_ids_stable_across_restarts() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let library = running.library().await?;
        ensure!(library.protocol == protocol::VERSION);
        ensure!(library.server_name == "Test Mini");
        ensure!(library.qualities == vec![Quality::Original]);
        ensure!(library.videos.len() == 2, "{:?}", library.videos);
        let film = library
            .videos
            .iter()
            .find(|v| v.file_name == "Film.mp4")
            .context("film")?;
        ensure!(film.id.len() == 40 && !film.id.contains('/'));
        ensure!(film.title == "Film.mp4");
        ensure!(film.size == VIDEO_SIZE as u64);
        ensure!(film.mime == "video/mp4");
        ensure!(film.complete && !film.poster && film.episode.is_none());
        ensure!(film.embedded_subtitles.is_empty());
        ensure!(
            film.subtitles
                == vec![
                    SubtitleFile {
                        index: 0,
                        file_name: "Film.en.srt".into(),
                        language: Some("en".into())
                    },
                    SubtitleFile {
                        index: 1,
                        file_name: "Film.srt".into(),
                        language: None
                    },
                ],
            "{:?}",
            film.subtitles
        );
        let episode = library
            .videos
            .iter()
            .find(|v| v.file_name == "The.Show.S01E02.mkv")
            .and_then(|v| v.episode.clone())
            .context("episode")?;
        ensure!((episode.season, episode.number) == (1, 2), "{episode:?}");
        // No listing field carries a path.
        let raw = running.get(&paths::library()).send().await?.text().await?;
        ensure!(!raw.contains(fixture.media.to_string_lossy().as_ref()));

        let mut ids: Vec<_> = library.videos.iter().map(|v| v.id.clone()).collect();
        ids.sort();
        running.server.shutdown().await;

        let again = fixture.start().await?;
        let mut after: Vec<_> = again
            .library()
            .await?
            .videos
            .into_iter()
            .map(|v| v.id)
            .collect();
        after.sort();
        ensure!(ids == after, "ids change across restarts");
        again.server.shutdown().await;

        // A different server (another salt) gives different ids.
        let other = Fixture::new()?;
        let mut config = other.config(Sources::Folders(vec![fixture.media.clone()]));
        config.token = other.token.clone();
        let server = Server::start(config).await?;
        let client = reqwest::Client::builder().no_proxy().build()?;
        let library: Library = client
            .get(format!("http://{}{}", server.addr(), paths::library()))
            .header(header::AUTHORIZATION, protocol::bearer(&other.token))
            .send()
            .await?
            .json()
            .await?;
        ensure!(library.videos.iter().all(|v| !ids.contains(&v.id)));
        server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_serves_single_ranges() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let bytes = pattern(VIDEO_SIZE);
        let size = VIDEO_SIZE as u64;

        let full = running.get(&paths::media(&id)).send().await?;
        ensure!(full.status() == StatusCode::OK);
        ensure!(header_value(&full, header::ACCEPT_RANGES) == "bytes");
        ensure!(header_value(&full, header::CONTENT_TYPE) == "video/mp4");
        ensure!(header_value(&full, header::CONTENT_LENGTH) == size.to_string());
        let etag = header_value(&full, header::ETAG);
        ensure!(
            etag.starts_with('"') && etag.ends_with('"') && etag.len() > 2,
            "{etag}"
        );
        ensure!(full.bytes().await?.as_ref() == bytes.as_slice());

        for (range, start, end) in [
            ("bytes=0-99".to_owned(), 0, 99),
            (
                format!("bytes={}-{}", size - 1, size - 1),
                size - 1,
                size - 1,
            ),
            (format!("bytes={}-", size - 1000), size - 1000, size - 1),
            ("bytes=1000000-".to_owned(), 1_000_000, size - 1),
            ("bytes=-10".to_owned(), size - 10, size - 1),
            (format!("bytes=5-{}", size + 50), 5, size - 1),
        ] {
            let response = running
                .get(&paths::media(&id))
                .header(header::RANGE, &range)
                .send()
                .await?;
            ensure!(
                response.status() == StatusCode::PARTIAL_CONTENT,
                "{range}: {}",
                response.status()
            );
            ensure!(
                header_value(&response, header::CONTENT_RANGE)
                    == format!("bytes {start}-{end}/{size}"),
                "{range}"
            );
            ensure!(
                header_value(&response, header::CONTENT_LENGTH) == (end - start + 1).to_string()
            );
            ensure!(header_value(&response, header::ETAG) == etag);
            let body = response.bytes().await?;
            ensure!(
                body.as_ref() == &bytes[start as usize..=end as usize],
                "{range} body"
            );
        }
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_refuses_multi_range_and_out_of_bounds() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let size = VIDEO_SIZE as u64;
        for range in [
            "bytes=0-1,5-6".to_owned(),
            format!("bytes={size}-"),
            format!("bytes={}-{}", size + 10, size + 20),
            "bytes=10-5".to_owned(),
            "bytes=-0".to_owned(),
            "bytes=x-y".to_owned(),
        ] {
            let response = running
                .get(&paths::media(&id))
                .header(header::RANGE, &range)
                .send()
                .await?;
            ensure!(
                response.status() == StatusCode::RANGE_NOT_SATISFIABLE,
                "{range}: {}",
                response.status()
            );
            ensure!(header_value(&response, header::CONTENT_RANGE) == format!("bytes */{size}"));
            error_message(response).await?;
        }
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn head_reports_lengths_without_a_body() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let size = VIDEO_SIZE as u64;
        let response = running
            .request(reqwest::Method::HEAD, &paths::media(&id))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK);
        ensure!(header_value(&response, header::CONTENT_LENGTH) == size.to_string());
        ensure!(header_value(&response, header::ACCEPT_RANGES) == "bytes");
        ensure!(!header_value(&response, header::ETAG).is_empty());
        ensure!(response.bytes().await?.is_empty());

        let response = running
            .request(reqwest::Method::HEAD, &paths::media(&id))
            .header(header::RANGE, "bytes=100-199")
            .send()
            .await?;
        ensure!(response.status() == StatusCode::PARTIAL_CONTENT);
        ensure!(header_value(&response, header::CONTENT_LENGTH) == "100");
        ensure!(header_value(&response, header::CONTENT_RANGE) == format!("bytes 100-199/{size}"));
        ensure!(response.bytes().await?.is_empty());
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn if_range_with_a_stale_etag_sends_the_whole_file() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let head = running
            .request(reqwest::Method::HEAD, &paths::media(&id))
            .send()
            .await?;
        let etag = header_value(&head, header::ETAG);

        let fresh = running
            .get(&paths::media(&id))
            .header(header::RANGE, "bytes=10-19")
            .header(header::IF_RANGE, &etag)
            .send()
            .await?;
        ensure!(fresh.status() == StatusCode::PARTIAL_CONTENT);
        ensure!(fresh.bytes().await?.as_ref() == &pattern(VIDEO_SIZE)[10..20]);

        for stale in [
            "\"0-0\"".to_owned(),
            format!("W/{etag}"),
            "Wed, 21 Oct 2015 07:28:00 GMT".to_owned(),
        ] {
            let response = running
                .get(&paths::media(&id))
                .header(header::RANGE, "bytes=10-19")
                .header(header::IF_RANGE, &stale)
                .send()
                .await?;
            ensure!(
                response.status() == StatusCode::OK,
                "{stale}: {}",
                response.status()
            );
            ensure!(header_value(&response, header::CONTENT_RANGE).is_empty());
            ensure!(response.bytes().await?.len() == VIDEO_SIZE);
        }

        // Replacing the file changes the tag.
        std::fs::write(fixture.media.join("Film.mp4"), pattern(VIDEO_SIZE - 1))?;
        let response = running
            .request(reqwest::Method::HEAD, &paths::media(&id))
            .send()
            .await?;
        ensure!(header_value(&response, header::ETAG) != etag);
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unverified_torrent_files_answer_conflict() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let film = fixture.media.join("Film.mp4");
        let partial = fixture.media.join("Partial.mkv");
        std::fs::write(&partial, pattern(1024))?;
        let infohash = "c".repeat(40);
        let settings = fixture.state.parent().unwrap().join("settings.json");
        std::fs::write(
            &settings,
            serde_json::json!({
                "volume": 0.5,
                "library": [
                    {"path": film, "title": "My Film", "duration": 61.5, "width": 1280, "height": 720},
                    {"path": partial, "title": "Partial", "torrent": {"infohash": infohash, "file_index": 1}},
                ],
                "unverified_torrent_files": [
                    {"path": partial, "identity": {"infohash": infohash, "file_index": 1}}
                ],
            })
            .to_string(),
        )?;
        let running = fixture.start_with(Sources::SettingsFile(settings)).await?;
        let library = running.library().await?;
        ensure!(library.videos.len() == 2);
        let film = &library.videos[0];
        ensure!(film.title == "My Film" && film.duration == 61.5 && (film.width, film.height) == (1280, 720));
        ensure!(film.complete);
        let partial = &library.videos[1];
        ensure!(!partial.complete);
        for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
            let response = running
                .request(method.clone(), &paths::media(&partial.id))
                .send()
                .await?;
            ensure!(response.status() == StatusCode::CONFLICT, "{method}");
        }
        let response = running.get(&paths::media(&partial.id)).send().await?;
        ensure!(error_message(response).await?.contains("downloading"));
        let response = running.get(&paths::hash(&partial.id)).send().await?;
        ensure!(response.status() == StatusCode::CONFLICT);
        // Transcodes answer the same as the file, not as an unknown id.
        for path in [
            paths::hls_playlist(&partial.id, Quality::Low720),
            paths::hls_init(&partial.id, Quality::Data480),
            paths::hls_segment(&partial.id, Quality::High1080, 0),
        ] {
            let response = running.get(&path).send().await?;
            ensure!(
                response.status() == StatusCode::CONFLICT,
                "{path}: {}",
                response.status()
            );
            ensure!(error_message(response).await?.contains("downloading"), "{path}");
        }
        let response = running.get(&paths::media(&film.id)).send().await?;
        ensure!(response.status() == StatusCode::OK);
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_readers_get_their_own_ranges() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let bytes = pattern(VIDEO_SIZE);
        let ranges = [
            (0usize, 2 * 1024 * 1024 - 1),
            (1_500_001, VIDEO_SIZE - 1),
            (777, 3_000_000),
        ];
        let mut readers = Vec::new();
        for (start, end) in ranges {
            // Separate clients, so each reader has its own connection.
            let client = reqwest::Client::builder().no_proxy().build()?;
            let url = format!("{}{}", running.base, paths::media(&id));
            let token = running.token.clone();
            readers.push(tokio::spawn(async move {
                let response = client
                    .get(url)
                    .header(header::AUTHORIZATION, protocol::bearer(&token))
                    .header(header::RANGE, format!("bytes={start}-{end}"))
                    .send()
                    .await?;
                anyhow::ensure!(response.status() == StatusCode::PARTIAL_CONTENT);
                Ok::<_, anyhow::Error>((start, end, response.bytes().await?))
            }));
        }
        for reader in readers {
            let (start, end, body) = reader.await??;
            ensure!(body.as_ref() == &bytes[start..=end], "{start}-{end}");
        }
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn binding_outside_tailscale_and_loopback_is_refused() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        for bind in [
            "0.0.0.0:0",
            "[::]:0",
            "192.168.1.10:0",
            "10.0.0.5:0",
            "8.8.8.8:0",
        ] {
            let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
            config.bind = bind.parse()?;
            let Err(error) = Server::start(config).await else {
                anyhow::bail!("{bind} was accepted");
            };
            ensure!(error.to_string().contains("Tailscale"), "{bind}: {error}");
        }
        // A token of the wrong shape is refused too.
        let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
        config.token = "short".into();
        ensure!(Server::start(config).await.is_err());
        // Two servers cannot share one state folder.
        let running = fixture.start().await?;
        ensure!(fixture.start().await.is_err());
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_round_trips_and_survives_restarts() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let response = running.get(&paths::progress(&id)).send().await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);

        let saved = Progress {
            position: 42.5,
            duration: 100.0,
            finished: false,
            updated: now() - 600,
            revision: 0,
        };
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&saved)
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        ensure!(same_progress(&response.json::<Progress>().await?, &saved));
        let got: Progress = running
            .get(&paths::progress(&id))
            .send()
            .await?
            .json()
            .await?;
        ensure!(same_progress(&got, &saved));

        // Much older progress from an offline client does not rewind it.
        let older = Progress {
            position: 1.0,
            updated: saved.updated - 3600,
            revision: 0,
            ..saved.clone()
        };
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&older)
            .send()
            .await?;
        ensure!(same_progress(&response.json::<Progress>().await?, &saved));

        // Within the same minute, the client wins.
        let close = Progress {
            position: 40.0,
            updated: saved.updated - 30,
            revision: 0,
            ..saved.clone()
        };
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&close)
            .send()
            .await?;
        ensure!(same_progress(&response.json::<Progress>().await?, &close));

        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .body("not json")
            .send()
            .await?;
        ensure!(response.status() == StatusCode::BAD_REQUEST);
        error_message(response).await?;
        running.server.shutdown().await;

        let again = fixture.start().await?;
        let got: Progress = again
            .get(&paths::progress(&id))
            .send()
            .await?
            .json()
            .await?;
        ensure!(same_progress(&got, &close));
        again.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// A client whose clock runs years ahead cannot pin its progress against
/// every later save: the time is lowered to a minute past the server's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_from_a_future_clock_is_clamped() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let before = now();
        let future = Progress {
            position: 99.0,
            duration: 100.0,
            finished: false,
            updated: before + 10 * 365 * 24 * 3600,
            revision: 0,
        };
        let stored: Progress = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&future)
            .send()
            .await?
            .json()
            .await?;
        ensure!(stored.position == 99.0);
        ensure!(
            stored.updated >= before && stored.updated <= now() + 60,
            "{} is not clamped near {before}",
            stored.updated
        );
        // A client with a correct clock saves over it.
        let later = Progress {
            position: 10.0,
            duration: 100.0,
            finished: false,
            updated: now(),
            revision: 0,
        };
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&later)
            .send()
            .await?;
        ensure!(same_progress(&response.json::<Progress>().await?, &later));
        // So does u64::MAX, clamped the same way without overflow.
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&Progress {
                updated: u64::MAX,
                revision: 0,
                ..later.clone()
            })
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK);
        ensure!(response.json::<Progress>().await?.updated <= now() + 60);
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subtitles_posters_and_hash_are_served() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let cache = fixture.state.parent().unwrap().join("thumbnails");
        std::fs::create_dir_all(&cache)?;
        let poster = cache.join("poster.png");
        std::fs::write(&poster, b"\x89PNG fake")?;
        let settings = fixture.state.parent().unwrap().join("settings.json");
        let film = fixture.media.join("Film.mp4");
        let episode = fixture.media.join("The Show/Season 1/The.Show.S01E02.mkv");
        std::fs::write(
            &settings,
            serde_json::json!({"library": [
                {"path": film, "title": "Film", "poster": poster},
                {"path": episode, "title": "Ep"},
            ]})
            .to_string(),
        )?;
        let mut config = fixture.config(Sources::SettingsFile(settings));
        config.poster_cache = Some(cache);
        let server = Server::start(config).await?;
        let running = Running {
            base: format!("http://{}", server.addr()),
            token: fixture.token.clone(),
            client: reqwest::Client::builder().no_proxy().build()?,
            server,
        };
        let library = running.library().await?;
        let film = &library.videos[0];
        let episode = &library.videos[1];
        ensure!(film.poster && !episode.poster);

        let response = running.get(&paths::poster(&film.id)).send().await?;
        ensure!(response.status() == StatusCode::OK);
        ensure!(header_value(&response, header::CONTENT_TYPE) == "image/png");
        ensure!(response.bytes().await?.as_ref() == b"\x89PNG fake");
        let response = running.get(&paths::poster(&episode.id)).send().await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);

        let list: Vec<SubtitleFile> = running
            .get(&paths::subtitles(&film.id))
            .send()
            .await?
            .json()
            .await?;
        ensure!(list == film.subtitles && list.len() == 2);
        let response = running.get(&paths::subtitle(&film.id, 1)).send().await?;
        ensure!(response.status() == StatusCode::OK);
        ensure!(header_value(&response, header::CONTENT_TYPE) == "application/x-subrip");
        ensure!(response.text().await?.contains("Hey"));
        let response = running.get(&paths::subtitle(&film.id, 2)).send().await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);

        let hash: serde_json::Value = running
            .get(&paths::hash(&film.id))
            .send()
            .await?
            .json()
            .await?;
        let expected = flick_fetch::subtitles::movie_hash(&fixture.media.join("Film.mp4"))?;
        ensure!(hash["hash"] == expected.as_str(), "{hash}");
        // Too small for the OpenSubtitles hash.
        let response = running.get(&paths::hash(&episode.id)).send().await?;
        ensure!(response.status() == StatusCode::UNPROCESSABLE_ENTITY);
        error_message(response).await?;
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// A sidecar over 16 MiB (a VobSub `.sub`, say) answers 413 instead of
/// being read into memory, and a symbolic link is never offered.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn large_sidecar_subtitles_are_refused() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        // Sparse, so the test writes nothing to disk.
        std::fs::File::create(fixture.media.join("Film.zz.sub"))?.set_len(17 * 1024 * 1024)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            fixture.media.join("Film.srt"),
            fixture.media.join("Film.aa.srt"),
        )?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let list: Vec<SubtitleFile> = running
            .get(&paths::subtitles(&id))
            .send()
            .await?
            .json()
            .await?;
        let names: Vec<_> = list.iter().map(|s| s.file_name.as_str()).collect();
        ensure!(
            names == ["Film.en.srt", "Film.srt", "Film.zz.sub"],
            "{names:?}"
        );
        let response = running.get(&paths::subtitle(&id, 2)).send().await?;
        ensure!(
            response.status() == StatusCode::PAYLOAD_TOO_LARGE,
            "{}",
            response.status()
        );
        let message = error_message(response).await?;
        ensure!(message.contains("16 MiB"), "{message}");
        // A small one is still served.
        let response = running.get(&paths::subtitle(&id, 0)).send().await?;
        ensure!(response.status() == StatusCode::OK);
        ensure!(response.text().await?.contains("Hi"));
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// Embedded subtitle extraction runs at most two FFmpeg processes at once,
/// and a track extracted once is served from the state folder afterwards.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn embedded_subtitle_extraction_is_capped_and_cached() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let bin = fixture.state.parent().unwrap().join("bin");
        std::fs::create_dir_all(&bin)?;
        let log = bin.join("extract.log");
        let script = |name: &str, body: String| -> Result<()> {
            let path = bin.join(name);
            std::fs::write(&path, body)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            Ok(())
        };
        script(
            "ffmpeg",
            format!(
                r#"#!/bin/sh
case "$*" in
  *-encoders*) echo ' V....D libx264              libx264 H.264'; exit 0 ;;
  *0:s:0*)
    echo "start $$" >> '{log}'
    sleep 1
    echo "end $$" >> '{log}'
    printf 'WEBVTT

00:00:01.000 --> 00:00:02.000
Hi
'
    exit 0 ;;
esac
exit 1
"#,
                log = log.display()
            ),
        )?;
        script(
            "ffprobe",
            r#"#!/bin/sh
echo '{"format":{"duration":"100"},"streams":[{"codec_type":"video","width":64,"height":64},{"codec_type":"subtitle","codec_name":"subrip"}]}'
"#
            .into(),
        )?;
        let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
        config.ffmpeg = Some(bin.join("ffmpeg"));
        let server = Server::start(config).await?;
        let running = std::sync::Arc::new(Running {
            base: format!("http://{}", server.addr()),
            token: fixture.token.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(20))
                .build()?,
            server,
        });
        let id = running.film_id().await?;
        let wave = |count: usize| {
            let requests: Vec<_> = (0..count)
                .map(|_| {
                    let running = running.clone();
                    let path = paths::embedded_subtitle(&id, 0);
                    tokio::spawn(async move {
                        let response = running.get(&path).send().await?;
                        ensure!(response.status() == StatusCode::OK, "{}", response.status());
                        Ok::<_, anyhow::Error>(response.text().await?)
                    })
                })
                .collect();
            async move {
                for request in requests {
                    let body = request.await??;
                    ensure!(body.starts_with("WEBVTT") && body.contains("Hi"), "{body}");
                }
                Ok::<_, anyhow::Error>(())
            }
        };
        wave(20).await?;
        let lines = std::fs::read_to_string(&log)?;
        let (mut running_now, mut most, mut starts) = (0i32, 0, 0);
        for line in lines.lines() {
            if line.starts_with("start") {
                running_now += 1;
                starts += 1;
            } else {
                running_now -= 1;
            }
            most = most.max(running_now);
        }
        ensure!(most <= 2, "{most} extractions at once:\n{lines}");
        ensure!((1..=2).contains(&starts), "{starts} extractions:\n{lines}");
        let cached = std::fs::read_dir(fixture.state.join("subtitles"))?.count();
        ensure!(cached == 1, "{cached} files in the subtitle cache");

        // The second wave is served from the cache without FFmpeg.
        wave(5).await?;
        ensure!(std::fs::read_to_string(&log)? == lines, "FFmpeg ran again");
        let Ok(running) = std::sync::Arc::try_unwrap(running) else {
            anyhow::bail!("a request still holds the server");
        };
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_ends_streams_in_progress() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let id = running.film_id().await?;
        let mut response = running.get(&paths::media(&id)).send().await?;
        ensure!(response.status() == StatusCode::OK);
        // Read one chunk, then stop the server with the rest unread.
        ensure!(response.chunk().await?.is_some());
        let started = std::time::Instant::now();
        running.server.shutdown().await;
        ensure!(
            started.elapsed() < Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
        let mut received = 0;
        let mut ended_early = false;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => received += chunk.len(),
                Ok(None) => break,
                Err(_) => {
                    ended_early = true;
                    break;
                }
            }
        }
        ensure!(
            ended_early || received < VIDEO_SIZE,
            "stream finished after shutdown"
        );
        ensure!(
            reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(2))
                .build()?
                .get(format!("{}{}", running.base, paths::library()))
                .send()
                .await
                .is_err(),
            "listener still accepts"
        );
        Ok(())
    })
    .await?
}

fn flick_serve(state: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_flick-serve"));
    command
        .arg("--state-dir")
        .arg(state)
        // A path that is not FFmpeg keeps the test off the real one.
        .arg("--ffmpeg")
        .arg(state.join("no-ffmpeg"))
        .env("RUST_LOG", "warn")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    command
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn flick_serve_prints_pairing_and_serves() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let print = |extra: &'static [&'static str]| {
            let mut command = flick_serve(&fixture.state);
            command
                .args(["--bind", "127.0.0.1:47999", "--print-pairing"])
                .args(extra);
            async move {
                let output = command.output().await?;
                ensure!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let line: serde_json::Value = serde_json::from_slice(&output.stdout)?;
                ensure!(line["listen"] == "127.0.0.1:47999", "{line}");
                Pairing::parse(line["pairing"].as_str().context("pairing")?)
            }
        };
        let pairing = print(&[]).await?;
        ensure!(pairing.host == "127.0.0.1" && pairing.port == 47999);
        ensure!(pairing.token == fixture.token, "the saved token is reused");
        ensure!(print(&[]).await?.token == fixture.token);
        let renewed = print(&["--new-token"]).await?;
        ensure!(renewed.token != fixture.token);
        ensure!(std::fs::read_to_string(fixture.state.join("token"))?.trim() == renewed.token);

        // Refusals happen before anything is served.
        for bind in ["0.0.0.0:47117", "192.168.1.10:47117"] {
            let output = flick_serve(&fixture.state)
                .args(["--bind", bind, "--folder"])
                .arg(&fixture.media)
                .output()
                .await?;
            ensure!(!output.status.success(), "{bind}");
            ensure!(output.stdout.is_empty(), "{bind}");
        }
        let output = flick_serve(&fixture.state)
            .args(["--bind", "127.0.0.1:0", "--print-pairing"])
            .output()
            .await?;
        ensure!(!output.status.success(), "port 0 has no stable pairing");

        // Start it, read the startup line, and use the pairing.
        let mut child = flick_serve(&fixture.state)
            .args(["--bind", "127.0.0.1:0", "--name", "Mini", "--folder"])
            .arg(&fixture.media)
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().context("stdout")?;
        let mut lines = tokio::io::AsyncBufReadExt::lines(tokio::io::BufReader::new(stdout));
        let line: serde_json::Value =
            serde_json::from_str(&lines.next_line().await?.context("startup line")?)?;
        let pairing = Pairing::parse(line["pairing"].as_str().context("pairing")?)?;
        ensure!(pairing.token == renewed.token && pairing.port != 0);
        ensure!(line["listen"] == format!("127.0.0.1:{}", pairing.port));
        let library: Library = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(format!("{}{}", pairing.base_url(), paths::library()))
            .header(header::AUTHORIZATION, protocol::bearer(&pairing.token))
            .send()
            .await?
            .json()
            .await?;
        ensure!(library.server_name == "Mini" && library.videos.len() == 2);

        #[cfg(unix)]
        {
            // launchd stops agents with SIGTERM; the server exits cleanly.
            let pid = child.id().context("pid")? as libc::pid_t;
            ensure!(unsafe { libc::kill(pid, libc::SIGTERM) } == 0);
            let status = child.wait().await?;
            ensure!(status.success(), "{status}");
        }
        #[cfg(not(unix))]
        child.kill().await?;
        Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_ffmpeg_only_original_is_offered() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let library = running.library().await?;
        ensure!(library.qualities == vec![Quality::Original]);
        let id = running.film_id().await?;
        for path in [
            paths::hls_playlist(&id, Quality::Low720),
            paths::hls_init(&id, Quality::Low720),
            paths::hls_segment(&id, Quality::Low720, 0),
            paths::embedded_subtitle(&id, 0),
        ] {
            let response = running.get(&path).send().await?;
            ensure!(
                response.status() == StatusCode::SERVICE_UNAVAILABLE,
                "{path}: {}",
                response.status()
            );
            let message = error_message(response).await?;
            ensure!(message.contains("FFmpeg"), "{path}: {message}");
        }
        // Original is never an HLS tier.
        let response = running
            .get(&paths::hls_playlist(&id, Quality::Original))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// Needs a real FFmpeg and a generated clip:
/// `bash scripts/make-test-video.sh /tmp/flick-test.mp4 --with-subtitles`
/// then `FLICK_TEST_VIDEO=/tmp/flick-test.mp4 cargo test … -- --ignored`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires FFmpeg on PATH or FLICK_FFMPEG, and FLICK_TEST_VIDEO"]
async fn with_ffmpeg_tiers_probed_details_and_embedded_subtitles_are_served() -> Result<()> {
    timeout(Duration::from_secs(120), async {
        let clip =
            PathBuf::from(std::env::var_os("FLICK_TEST_VIDEO").context("Set FLICK_TEST_VIDEO")?);
        let fixture = Fixture::new()?;
        std::fs::copy(&clip, fixture.media.join("Clip.mp4"))?;
        let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
        config.ffmpeg = std::env::var_os("FLICK_FFMPEG").map(PathBuf::from);
        let server = Server::start(config).await?;
        let running = Running {
            base: format!("http://{}", server.addr()),
            token: fixture.token.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(60))
                .build()?,
            server,
        };
        let mut clip_entry = None;
        for _ in 0..50 {
            let library = running.library().await?;
            ensure!(
                library.qualities == Quality::ALL.to_vec(),
                "{:?}",
                library.qualities
            );
            let entry = library
                .videos
                .into_iter()
                .find(|v| v.file_name == "Clip.mp4")
                .context("Clip.mp4 is listed")?;
            if entry.duration > 0.0 && entry.width > 0 {
                clip_entry = Some(entry);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let clip_entry = clip_entry.context("ffprobe filled in the duration and size")?;
        ensure!(
            clip_entry.audio_tracks.len() == 1 && clip_entry.audio_tracks[0].channels > 0,
            "the generated clip has one audio track: {:?}",
            clip_entry.audio_tracks
        );
        let response = running
            .get(&paths::hls_playlist(&clip_entry.id, Quality::Data480))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        let playlist = response.text().await?;
        ensure!(playlist.starts_with("#EXTM3U") && playlist.contains("#EXT-X-ENDLIST"));
        let response = running
            .get(&paths::hls_segment(&clip_entry.id, Quality::Data480, 0))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        ensure!(response.bytes().await?.len() > 1000);
        if let Some(track) = clip_entry.embedded_subtitles.iter().find(|s| s.text) {
            let response = running
                .get(&paths::embedded_subtitle(&clip_entry.id, track.track))
                .send()
                .await?;
            ensure!(response.status() == StatusCode::OK, "{}", response.status());
            ensure!(header_value(&response, header::CONTENT_TYPE).starts_with("text/vtt"));
            ensure!(response.text().await?.starts_with("WEBVTT"));
        } else {
            eprintln!("the clip has no text subtitle track; extraction not exercised");
        }
        let response = running
            .get(&paths::embedded_subtitle(&clip_entry.id, 99))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// The listing carries this machine's own Wake-on-LAN addresses unless the
/// owner turned them off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hardware_is_listed_only_when_advertised() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let listed = running.library().await?.hardware;
        let expected = flick_remote::hardware::local();
        let expected =
            (!expected.mac.is_empty() || !expected.lan_ips.is_empty()).then_some(expected);
        ensure!(listed == expected, "{listed:?} != {expected:?}");
        if let Some(hardware) = &listed {
            for ip in &hardware.lan_ips {
                let ip: std::net::Ipv4Addr = ip.parse()?;
                ensure!(ip.is_private(), "{ip} is not a LAN address");
            }
            ensure!(hardware.mac.len() <= 8 && hardware.lan_ips.len() <= 8);
            for mac in &hardware.mac {
                ensure!(
                    mac != "02:00:00:00:00:00" && mac != "00:00:00:00:00:00",
                    "{mac} wakes nothing"
                );
            }
        } else {
            eprintln!("this machine reports no LAN interface; only absence is checked");
        }
        running.server.shutdown().await;

        let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
        config.advertise_hardware = false;
        let server = Server::start(config).await?;
        let library: Library = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(format!("http://{}{}", server.addr(), paths::library()))
            .header(header::AUTHORIZATION, protocol::bearer(&fixture.token))
            .send()
            .await?
            .json()
            .await?;
        ensure!(library.hardware.is_none(), "{:?}", library.hardware);
        server.shutdown().await;
        Ok(())
    })
    .await?
}

/// A position saved with `PUT /v1/progress` comes back in the listing, so
/// Continue Watching follows the person; videos without one have none.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_listing_carries_saved_progress() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let running = fixture.start().await?;
        let library = running.library().await?;
        ensure!(library.videos.iter().all(|video| video.resume.is_none()));
        let id = running.film_id().await?;
        let saved = Progress {
            position: 61.5,
            duration: 120.0,
            finished: false,
            updated: now() - 5,
            revision: 0,
        };
        let response = running
            .request(reqwest::Method::PUT, &paths::progress(&id))
            .json(&saved)
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK);
        let library = running.library().await?;
        for video in &library.videos {
            if video.id == id {
                ensure!(
                    video
                        .resume
                        .as_ref()
                        .is_some_and(|resume| same_progress(resume, &saved) && resume.revision == 1),
                    "{:?}",
                    video.resume
                );
            } else {
                ensure!(
                    video.resume.is_none(),
                    "{}: {:?}",
                    video.file_name,
                    video.resume
                );
            }
        }
        running.server.shutdown().await;
        // The listing reads the saved file, so it survives a restart.
        let again = fixture.start().await?;
        let film = again
            .library()
            .await?
            .videos
            .into_iter()
            .find(|video| video.id == id)
            .context("Film.mp4 is listed")?;
        ensure!(
            film.resume
                .as_ref()
                .is_some_and(|resume| same_progress(resume, &saved) && resume.revision == 1)
        );
        again.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// A stand-in ffprobe reports two audio streams; the listing shows them,
/// and `?audio=1` on a tier makes FFmpeg map `0:a:1` for that job.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn audio_tracks_are_listed_and_chosen_for_transcodes() -> Result<()> {
    use flick_remote::protocol::AudioTrack;
    use std::os::unix::fs::PermissionsExt;
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let bin = fixture.state.parent().unwrap().join("bin");
        std::fs::create_dir_all(&bin)?;
        let log = bin.join("args.log");
        let script = |name: &str, body: String| -> Result<()> {
            let path = bin.join(name);
            std::fs::write(&path, body)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            Ok(())
        };
        // Like FFmpeg with -f hls: init.mp4, then each segment, renamed
        // into place when complete. Every run's arguments are logged.
        script(
            "ffmpeg",
            format!(
                r#"#!/bin/sh
case "$*" in
  *-encoders*) echo ' V....D libx264              libx264 H.264'; exit 0 ;;
esac
echo "$*" >> '{log}'
start=0; pattern=''; prev=''
for arg in "$@"; do
  case "$prev" in
    -start_number) start="$arg" ;;
    -hls_segment_filename) pattern="$arg" ;;
  esac
  prev="$arg"
done
out="${{pattern%/*}}"
printf 'init\n' > "$out/init.mp4"
n=$start
while [ "$n" -lt 25 ]; do
  printf 'segment %s\n' "$n" > "$out/$n.m4s.tmp"
  mv "$out/$n.m4s.tmp" "$out/$n.m4s"
  n=$((n + 1))
  sleep 0.05
done
"#,
                log = log.display()
            ),
        )?;
        script(
            "ffprobe",
            r#"#!/bin/sh
echo '{"format":{"duration":"100"},"streams":[{"codec_type":"video","codec_name":"hevc","width":64,"height":64},{"codec_type":"audio","codec_name":"eac3","channels":6,"tags":{"language":"eng","title":"Surround"}},{"codec_type":"audio","channels":2,"tags":{"language":"jpn"}}]}'
"#
            .into(),
        )?;
        let mut config = fixture.config(Sources::Folders(vec![fixture.media.clone()]));
        config.ffmpeg = Some(bin.join("ffmpeg"));
        let server = Server::start(config).await?;
        let running = Running {
            base: format!("http://{}", server.addr()),
            token: fixture.token.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(20))
                .build()?,
            server,
        };
        // ffprobe runs in the background; the listing fills in once it has.
        let mut film = None;
        for _ in 0..100 {
            let found = running
                .library()
                .await?
                .videos
                .into_iter()
                .find(|v| v.file_name == "Film.mp4")
                .context("Film.mp4 is listed")?;
            if !found.audio_tracks.is_empty() {
                film = Some(found);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let film = film.context("the audio tracks reached the listing")?;
        ensure!(
            film.audio_tracks
                == [
                    AudioTrack {
                        track: 0,
                        language: Some("eng".into()),
                        title: Some("Surround".into()),
                        channels: 6,
                        codec: Some("eac3".into()),
                    },
                    AudioTrack {
                        track: 1,
                        language: Some("jpn".into()),
                        title: None,
                        channels: 2,
                        codec: None,
                    }
                ],
            "{:?}",
            film.audio_tracks
        );
        ensure!(
            film.video_codec.as_deref() == Some("hevc"),
            "{:?}",
            film.video_codec
        );
        let q = Quality::Low720;
        let response = running
            .get(&paths::hls_playlist_audio(&film.id, q, 1))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        let playlist = response.text().await?;
        ensure!(playlist.contains("#EXT-X-MAP:URI=\"init.mp4?audio=1\""), "{playlist}");
        ensure!(playlist.contains("\n0.m4s?audio=1\n"), "{playlist}");
        for path in [
            format!("{}?audio=1", paths::hls_segment(&film.id, q, 0)),
            format!("{}?audio=1", paths::hls_init(&film.id, q)),
        ] {
            let response = running.get(&path).send().await?;
            ensure!(response.status() == StatusCode::OK, "{path}: {}", response.status());
        }
        let runs = std::fs::read_to_string(&log)?;
        ensure!(runs.lines().count() == 1, "{runs}");
        ensure!(runs.contains("-map 0:a:1 "), "{runs}");
        let response = running.get(&paths::hls_segment(&film.id, q, 0)).send().await?;
        ensure!(response.status() == StatusCode::OK, "{}", response.status());
        let runs = std::fs::read_to_string(&log)?;
        ensure!(runs.lines().count() == 2, "the default track is its own job: {runs}");
        ensure!(runs.lines().nth(1).unwrap().contains("-map 0:a:0? "), "{runs}");
        let response = running
            .get(&paths::hls_playlist_audio(&film.id, q, 2))
            .send()
            .await?;
        ensure!(response.status() == StatusCode::NOT_FOUND);
        error_message(response).await?;
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}

/// The cache cap removes the oldest entries first, by modification time,
/// counts a folder as one entry, and never removes a kept entry.
#[test]
fn caches_are_pruned_oldest_first() -> Result<()> {
    use flick_remote::cache;
    use std::time::SystemTime;
    let root = tempfile::tempdir()?;
    let dir = root.path().join("cache");
    ensure!(
        cache::prune(&dir, 0, |_| false)? == cache::Pruned::default(),
        "a missing folder is empty"
    );
    std::fs::create_dir_all(&dir)?;
    let base = SystemTime::now() - Duration::from_secs(3600);
    let write = |name: &str, size: usize, age_rank: u64| -> Result<PathBuf> {
        let path = dir.join(name);
        std::fs::write(&path, vec![b'x'; size])?;
        std::fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(base + Duration::from_secs(age_rank * 60))?;
        Ok(path)
    };
    let oldest = write("a.vtt", 100, 0)?;
    let kept = write("b.vtt", 100, 1)?;
    let middle = write("c.vtt", 100, 2)?;
    let newest = write("d.vtt", 100, 4)?;
    let folder = dir.join("leftover");
    std::fs::create_dir_all(folder.join("inner"))?;
    std::fs::write(folder.join("inner").join("x.m4s"), vec![0; 150])?;
    // Windows opens a folder only with backup semantics, and changing its
    // time needs write-attributes access.
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::File::options()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&folder)?
    };
    #[cfg(not(windows))]
    let handle = std::fs::File::open(&folder)?;
    handle.set_modified(base + Duration::from_secs(3 * 60))?;
    drop(handle);

    // 550 bytes in all; under the cap nothing goes.
    let pruned = cache::prune(&dir, 1000, |_| false)?;
    ensure!(
        pruned
            == cache::Pruned {
                removed: 0,
                kept_bytes: 550
            },
        "{pruned:?}"
    );
    // To 260: a (oldest) goes, b is kept, c and then the folder go.
    let pruned = cache::prune(&dir, 260, |path| path == kept)?;
    ensure!(
        pruned
            == cache::Pruned {
                removed: 3,
                kept_bytes: 200
            },
        "{pruned:?}"
    );
    ensure!(!oldest.exists() && !middle.exists() && !folder.exists());
    ensure!(kept.exists() && newest.exists());
    let pruned = cache::prune(&dir, 0, |_| false)?;
    ensure!(
        pruned
            == cache::Pruned {
                removed: 2,
                kept_bytes: 0
            },
        "{pruned:?}"
    );
    Ok(())
}

/// At startup the subtitle cache loses temporary files an earlier process
/// left behind, and keeps finished entries.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn startup_sweeps_leftover_cache_files() -> Result<()> {
    timeout(DEADLINE, async {
        let fixture = Fixture::new()?;
        let cache = fixture.state.join("subtitles");
        std::fs::create_dir_all(&cache)?;
        let leftover = cache.join(".4000000000-3.tmp");
        let entry = cache.join("0123456789abcdef0123456789abcdef01234567.vtt");
        std::fs::write(&leftover, b"half a file")?;
        std::fs::write(&entry, b"WEBVTT\n")?;
        let running = fixture.start().await?;
        ensure!(!leftover.exists(), "the leftover temporary file is removed");
        ensure!(entry.exists(), "a finished entry under the cap is kept");
        running.server.shutdown().await;
        Ok(())
    })
    .await?
}
