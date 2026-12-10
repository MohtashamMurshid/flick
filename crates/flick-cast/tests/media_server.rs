use std::{
    io::Write,
    net::{Ipv4Addr, SocketAddrV4},
    time::Duration,
};

use flick_cast::{MediaServer, content_type};
use reqwest::{
    Client, Method, StatusCode,
    header::{
        ACCEPT_RANGES, ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_ORIGIN,
        ACCESS_CONTROL_REQUEST_HEADERS, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ORIGIN, RANGE,
    },
    redirect::Policy,
};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

async fn start() -> (MediaServer, Client) {
    let server = MediaServer::bind(SocketAddrV4::new(LOCAL, 0))
        .await
        .unwrap();
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    (server, client)
}

#[tokio::test]
async fn serves_files_with_ranges_head_and_cors() {
    let (server, client) = start().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.MP4");
    tokio::fs::write(&file, b"0123456789").await.unwrap();
    let media = server.serve_file(&file, LOCAL).await.unwrap();
    assert_eq!(media.content_type, "video/mp4");
    assert!(
        media
            .url
            .starts_with(&format!("http://{LOCAL}:{}/", server.port()))
    );

    let full = client.get(&media.url).send().await.unwrap();
    assert_eq!(full.status(), StatusCode::OK);
    assert_eq!(full.headers()[CONTENT_TYPE], "video/mp4");
    assert_eq!(full.headers()[CONTENT_LENGTH], "10");
    assert_eq!(full.headers()[ACCEPT_RANGES], "bytes");
    assert_eq!(full.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(full.bytes().await.unwrap(), "0123456789");

    for (range, content_range, body) in [
        ("bytes=2-4", "bytes 2-4/10", "234"),
        ("bytes=7-", "bytes 7-9/10", "789"),
        ("bytes=-4", "bytes 6-9/10", "6789"),
        ("bytes=8-99", "bytes 8-9/10", "89"),
        ("bytes=-99", "bytes 0-9/10", "0123456789"),
    ] {
        let response = client
            .get(&media.url)
            .header(RANGE, range)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[CONTENT_RANGE], content_range);
        assert_eq!(response.headers()[CONTENT_LENGTH], body.len().to_string());
        assert_eq!(response.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert_eq!(response.bytes().await.unwrap(), body);
    }

    for range in [
        "bytes=99-",
        "bytes=5-2",
        "bytes=-0",
        "bytes=bogus",
        "bytes=0-1,4-5",
    ] {
        let response = client
            .get(&media.url)
            .header(RANGE, range)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(response.headers()[CONTENT_RANGE], "bytes */10");
        assert_eq!(response.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    }

    let head = client.head(&media.url).send().await.unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()[CONTENT_LENGTH], "10");
    assert_eq!(head.headers()[CONTENT_TYPE], "video/mp4");
    assert_eq!(head.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert!(head.bytes().await.unwrap().is_empty());

    let unknown = client
        .get(format!("http://{LOCAL}:{}/media/unknown", server.port()))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn serves_generated_subtitles_and_revokes_tokens() {
    let (server, client) = start().await;
    let vtt = "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n";
    let media = server.serve_bytes(vtt, "text/vtt", LOCAL).await.unwrap();
    let again = server.serve_bytes(vtt, "text/vtt", LOCAL).await.unwrap();
    assert_ne!(media.token, again.token);
    assert_eq!(media.token.len(), 48);
    assert!(media.token.bytes().all(|byte| byte.is_ascii_hexdigit()));

    let preflight = client
        .request(Method::OPTIONS, &media.url)
        .header(ORIGIN, "https://example.test")
        .header(ACCESS_CONTROL_REQUEST_HEADERS, "Range")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), StatusCode::NO_CONTENT);
    assert_eq!(preflight.headers()[ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    assert_eq!(preflight.headers()[ACCESS_CONTROL_ALLOW_HEADERS], "Range");

    let response = client.get(&media.url).send().await.unwrap();
    assert_eq!(response.headers()[CONTENT_TYPE], "text/vtt");
    assert_eq!(response.bytes().await.unwrap(), vtt);

    let range = client
        .get(&media.url)
        .header(RANGE, "bytes=0-5")
        .send()
        .await
        .unwrap();
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(range.bytes().await.unwrap(), "WEBVTT");
    assert!(server.remove(&media.token).await);
    assert!(!server.remove(&media.token).await);
    assert_eq!(
        client.get(&media.url).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client.get(&again.url).send().await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn streams_a_file_across_many_read_buffers() {
    let (server, client) = start().await;
    let mut file = tempfile::Builder::new().suffix(".webm").tempfile().unwrap();
    for byte in 0..32u8 {
        file.write_all(&vec![byte; 64 * 1024]).unwrap();
    }
    file.flush().unwrap();
    let media = server.serve_file(file.path(), LOCAL).await.unwrap();
    let body = client
        .get(&media.url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(body.len(), 2 * 1024 * 1024);
    assert!(
        body.as_chunks::<{ 64 * 1024 }>()
            .0
            .iter()
            .enumerate()
            .all(|(index, block)| { block.iter().all(|&byte| byte == index as u8) })
    );
}

// Extending a file and writing only its tail creates a sparse fixture on Unix.
#[cfg(unix)]
#[tokio::test]
async fn supports_ranges_at_offsets_beyond_four_gibibytes() {
    use std::io::{Seek, SeekFrom};

    let (server, client) = start().await;
    let mut file = tempfile::Builder::new().suffix(".mkv").tempfile().unwrap();
    let offset = 5u64 * 1024 * 1024 * 1024;
    file.seek(SeekFrom::Start(offset)).unwrap();
    file.write_all(b"end!").unwrap();
    file.flush().unwrap();
    let media = server.serve_file(file.path(), LOCAL).await.unwrap();

    let head = client.head(&media.url).send().await.unwrap();
    assert_eq!(head.headers()[CONTENT_LENGTH], (offset + 4).to_string());
    let response = client
        .get(&media.url)
        .header(RANGE, format!("bytes={offset}-"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers()[CONTENT_RANGE],
        format!("bytes {offset}-{}/{}", offset + 3, offset + 4)
    );
    assert_eq!(response.bytes().await.unwrap(), "end!");
}

#[test]
fn recognizes_media_and_subtitle_extensions() {
    for (extension, mime) in [
        ("mp4", "video/mp4"),
        ("m4v", "video/mp4"),
        ("mov", "video/quicktime"),
        ("webm", "video/webm"),
        ("mkv", "video/x-matroska"),
        ("mp3", "audio/mpeg"),
        ("m4a", "audio/mp4"),
        ("aac", "audio/aac"),
        ("flac", "audio/flac"),
        ("wav", "audio/wav"),
        ("ogg", "audio/ogg"),
        ("opus", "audio/ogg"),
        ("vtt", "text/vtt"),
        ("srt", "application/x-subrip"),
        ("unknown", "application/octet-stream"),
    ] {
        assert_eq!(content_type(format!("media.{extension}")), mime);
    }
}

#[tokio::test]
async fn serves_a_folders_files_as_they_appear_and_nothing_outside_it() {
    let (server, client) = start().await;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("hls");
    tokio::fs::create_dir(&folder).await.unwrap();
    tokio::fs::write(root.path().join("secret.txt"), b"private")
        .await
        .unwrap();
    tokio::fs::write(folder.join("stream.m3u8"), b"#EXTM3U\n")
        .await
        .unwrap();
    let media = server.serve_folder(&folder, LOCAL).await.unwrap();

    let playlist = client
        .get(format!("{}/stream.m3u8", media.url))
        .send()
        .await
        .unwrap();
    assert_eq!(playlist.status(), StatusCode::OK);
    assert_eq!(
        playlist.headers()[CONTENT_TYPE],
        "application/vnd.apple.mpegurl"
    );
    assert_eq!(playlist.headers()["cache-control"], "no-cache");
    assert_eq!(playlist.bytes().await.unwrap(), "#EXTM3U\n");

    // A segment written after the folder was registered.
    tokio::fs::write(folder.join("stream0.ts"), b"segment")
        .await
        .unwrap();
    let segment = client
        .get(format!("{}/stream0.ts", media.url))
        .send()
        .await
        .unwrap();
    assert_eq!(segment.status(), StatusCode::OK);
    assert_eq!(segment.headers()[CONTENT_TYPE], "video/mp2t");
    assert_eq!(segment.bytes().await.unwrap(), "segment");

    for outside in [
        "..%2Fsecret.txt",
        "%2E%2E%2Fsecret.txt",
        ".hidden",
        "missing.ts",
    ] {
        let response = client
            .get(format!("{}/{outside}", media.url))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{outside}");
    }
    // The folder itself is not a file.
    assert_eq!(
        client.get(&media.url).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert!(server.remove(&media.token).await);
    assert_eq!(
        client
            .get(format!("{}/stream.m3u8", media.url))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

/// The page's configuration, from its JSON script block.
fn page_config(html: &str) -> serde_json::Value {
    let config = html
        .split_once(r#"<script type="application/json" id="flick-config">"#)
        .expect("configuration block")
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    serde_json::from_str(config).unwrap()
}

#[tokio::test]
async fn a_browser_opening_a_link_gets_a_player_page_and_players_get_the_media() {
    let (server, client) = start().await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Night Train.mkv");
    tokio::fs::write(&file, b"0123456789").await.unwrap();
    let media = server.serve_file(&file, LOCAL).await.unwrap();
    let path = format!("/media/{}", media.token);

    let page = client
        .get(&media.url)
        .header("sec-fetch-dest", "document")
        .header("accept", "text/html,*/*;q=0.8")
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(page.headers()["cache-control"], "no-store");
    assert_eq!(page.headers()["referrer-policy"], "no-referrer");
    assert!(
        page.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("script-src 'self'")
    );
    let config = page_config(&page.text().await.unwrap());
    // Without the application's details: the file's name and container.
    assert_eq!(config["title"], "Night Train.mkv");
    assert_eq!(config["src"], path);
    assert_eq!(config["mime"], "video/x-matroska");
    assert_eq!(config["codecs"], serde_json::Value::Null);
    assert_eq!(config["video"], true);
    assert_eq!(config["converted"], serde_json::Value::Null);
    assert!(config["hlsjs"].as_str().unwrap().starts_with("/web/hls-"));

    // The page's <video> element, VLC, and TVs get the file.
    for destination in [Some("video"), Some("empty"), None] {
        let mut request = client.get(&media.url).header("accept", "*/*");
        if let Some(destination) = destination {
            request = request.header("sec-fetch-dest", destination);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.headers()[CONTENT_TYPE], "video/x-matroska");
        assert_eq!(response.headers()["vary"], "Sec-Fetch-Dest, Accept");
        assert_eq!(response.bytes().await.unwrap(), "0123456789");
    }

    assert!(
        server
            .set_page(
                &media.token,
                flick_cast::BrowserPage {
                    title: "Night Train".into(),
                    video_codec: Some("h264".into()),
                    audio_codec: Some("dts".into()),
                    converted: Some("/convert/index.m3u8".into()),
                },
            )
            .await
    );
    let page = client
        .get(&media.url)
        .header("sec-fetch-dest", "document")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let config = page_config(&page);
    assert_eq!(config["title"], "Night Train");
    assert_eq!(config["unplayable"], true);
    assert_eq!(config["converted"], "/convert/index.m3u8");
    assert!(!server.set_page("missing", Default::default()).await);
}

#[tokio::test]
async fn a_browser_opening_a_converted_streams_playlist_gets_a_player_page() {
    let (server, client) = start().await;
    let folder = tempfile::tempdir().unwrap();
    tokio::fs::write(folder.path().join("stream.m3u8"), b"#EXTM3U\n")
        .await
        .unwrap();
    let media = server.serve_folder(folder.path(), LOCAL).await.unwrap();
    server
        .set_page(
            &media.token,
            flick_cast::BrowserPage {
                title: "Live".into(),
                ..Default::default()
            },
        )
        .await;
    let url = format!("{}/stream.m3u8", media.url);
    let page = client
        .get(&url)
        .header("sec-fetch-dest", "document")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let config = page_config(&page);
    assert_eq!(config["title"], "Live");
    assert_eq!(
        config["stream"],
        format!("/media/{}/stream.m3u8", media.token)
    );

    // hls.js and Safari fetch the playlist itself.
    let playlist = client
        .get(&url)
        .header("sec-fetch-dest", "empty")
        .send()
        .await
        .unwrap();
    assert_eq!(playlist.headers()["vary"], "Sec-Fetch-Dest, Accept");
    assert_eq!(playlist.bytes().await.unwrap(), "#EXTM3U\n");
}

#[tokio::test]
async fn subtitles_and_images_are_never_pages() {
    let (server, client) = start().await;
    let subtitle = server
        .serve_bytes("WEBVTT\n", "text/vtt", LOCAL)
        .await
        .unwrap();
    let response = client
        .get(&subtitle.url)
        .header("sec-fetch-dest", "document")
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()[CONTENT_TYPE], "text/vtt");
    assert_eq!(response.bytes().await.unwrap(), "WEBVTT\n");
}

#[tokio::test]
async fn serves_the_pages_scripts_and_the_applications_routes() {
    let routes =
        axum::Router::new().route("/convert/ping", axum::routing::get(|| async { "pong" }));
    let server = MediaServer::bind_with(SocketAddrV4::new(LOCAL, 0), routes)
        .await
        .unwrap();
    let base = format!("http://{LOCAL}:{}", server.port());
    let client = Client::builder().no_proxy().build().unwrap();

    let player = client
        .get(format!("{base}/web/player.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(player.status(), StatusCode::OK);
    assert_eq!(
        player.headers()[CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );
    assert!(player.text().await.unwrap().contains("flick-config"));
    // The controls are Flick's shared browser player.
    for (path, kind, needle) in [
        (
            "/web/flick-player.js",
            "text/javascript; charset=utf-8",
            "class FlickPlayer",
        ),
        (
            "/web/flick-player.css",
            "text/css; charset=utf-8",
            ".fp-bar",
        ),
    ] {
        let response = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()[CONTENT_TYPE], kind, "{path}");
        assert!(response.text().await.unwrap().contains(needle), "{path}");
    }

    let page = client
        .get(format!("{base}/media/missing"))
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::NOT_FOUND);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("clip.mp4");
    tokio::fs::write(&file, b"x").await.unwrap();
    let media = server.serve_file(&file, LOCAL).await.unwrap();
    let html = client
        .get(&media.url)
        .header("sec-fetch-dest", "document")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let hls = page_config(&html)["hlsjs"].as_str().unwrap().to_owned();
    let script = client.get(format!("{base}{hls}")).send().await.unwrap();
    assert_eq!(script.status(), StatusCode::OK);
    assert!(
        script.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("immutable")
    );
    assert!(script.text().await.unwrap().contains("isSupported"));
    assert_eq!(
        client
            .get(format!("{base}/web/other.js"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!("{base}/convert/ping"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "pong"
    );
}
