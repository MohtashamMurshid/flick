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
