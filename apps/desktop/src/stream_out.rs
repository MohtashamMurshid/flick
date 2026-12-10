//! Streaming the playing video to other devices on the network, as VLC's
//! Stream output does: an HTTP link that VLC, a browser, a TV, or another
//! Flick opens, behind an unguessable token, until streaming stops.
//!
//! - **As it is**: the file, with seeking, through `flick-cast`'s server.
//!   A browser that opens the link gets a player page instead, which plays
//!   the file when the browser can, and otherwise an HLS conversion made
//!   by FFmpeg as the browser asks for it, from any point, by the remote
//!   library's job manager ([`Conversion`]).
//! - **Converted**: H.264 and AAC in HLS, encoded from the current moment
//!   by libmpv's encoder (VideoToolbox on macOS) into a folder the server
//!   reads as it grows, for TVs and phones that can't play the original,
//!   and for streams, which have no file to serve. A browser gets a player
//!   page for it too.

use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail};
use axum::{
    Router,
    extract::{Path as UrlPath, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use flick_cast::BrowserPage;
use flick_remote::{
    hls::{self, HlsState, ResolvedVideo},
    protocol::Quality,
    transcode::{self, Encoder},
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tower::ServiceExt;

/// What browsers that can't play a file get: 1080p H.264 at 6 Mbit/s and
/// AAC, as a converted stream has.
const BROWSER_QUALITY: Quality = Quality::Standard1080;

pub struct StreamOut {
    runtime: Option<tokio::runtime::Runtime>,
    _server: flick_cast::MediaServer,
    /// The link at each of this computer's network addresses.
    pub urls: Vec<String>,
    /// Whether the video is converted as it streams.
    pub converted: bool,
    /// Stops a converted stream's encoder.
    cancel: Option<Arc<AtomicBool>>,
    /// A converted stream's segments, kept until streaming stops: a file
    /// converts faster than it plays, and players fetch it for longer.
    _folder: Option<tempfile::TempDir>,
    /// The file converted for browsers that can't play it as it is.
    conversion: Option<Arc<Conversion>>,
}

/// The HLS conversion a browser gets when it can't play the streamed file
/// as it is. Nothing runs until a browser asks for it: the first request
/// finds FFmpeg and reads the file, and the remote library's job manager
/// then encodes segments ahead of the browser, restarting where it seeks.
struct Conversion {
    path: PathBuf,
    /// The file's token; the conversion answers for no other.
    token: OnceLock<String>,
    /// None when there is no FFmpeg, or the file's length can't be read.
    ready: tokio::sync::OnceCell<Option<Converter>>,
}

struct Converter {
    hls: Arc<HlsState>,
    routes: Router,
    /// The jobs' segments, removed when streaming stops.
    _folder: tempfile::TempDir,
}

impl Conversion {
    fn routes(self: &Arc<Self>) -> Router {
        Router::new()
            .route("/v1/hls/{id}/{*file}", get(convert))
            .with_state(self.clone())
    }

    /// The playlist the player page plays, once the file has a token.
    fn playlist(token: &str) -> String {
        format!("/v1/hls/{token}/{}/index.m3u8", BROWSER_QUALITY.as_str())
    }

    async fn prepare(&self) -> Option<Converter> {
        let token = self.token.get()?.clone();
        let Some(encoder) = ffmpeg().await else {
            tracing::info!("No FFmpeg to convert the stream for a browser");
            return None;
        };
        let info = match transcode::inspect(&encoder, &self.path).await {
            Ok(info) if hls::segment_count(info.duration) > 0 => info,
            Ok(_) => {
                tracing::info!(
                    "The streamed file's length is unknown, so browsers get it as it is"
                );
                return None;
            }
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "Could not read the streamed file for a browser");
                return None;
            }
        };
        let folder = match tempfile::Builder::new().prefix("flick-browser-").tempdir() {
            Ok(folder) => folder,
            Err(error) => {
                tracing::warn!(%error, "Could not make a folder for a browser's conversion");
                return None;
            }
        };
        let video = ResolvedVideo {
            path: self.path.clone(),
            info,
            complete: true,
        };
        let resolve: hls::Resolver = Arc::new(move |id| (id == token).then(|| video.clone()));
        // Its own folder: the job manager clears leftover jobs from the
        // folder it is given, which must not be another server's.
        let hls = Arc::new(HlsState::new(
            Some(encoder),
            2,
            folder.path().to_owned(),
            resolve,
        ));
        Some(Converter {
            routes: hls::router(hls.clone()),
            hls,
            _folder: folder,
        })
    }
}

/// `/v1/hls/{token}/…`: the conversion's playlist, init segment, and
/// segments, set up by the first request.
async fn convert(
    State(conversion): State<Arc<Conversion>>,
    UrlPath((id, _)): UrlPath<(String, String)>,
    request: Request,
) -> Response {
    if conversion.token.get().is_none_or(|token| *token != id) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match conversion.ready.get_or_init(|| conversion.prepare()).await {
        Some(converter) => {
            // Without this route's path parameters, which axum would hand
            // to the HLS routes' own along with theirs.
            let (mut parts, body) = request.into_parts();
            parts.extensions = Default::default();
            let request = Request::from_parts(parts, body);
            match converter.routes.clone().oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// FFmpeg for conversions: `FLICK_FFMPEG`, else the one bundled with
/// Flick, else one installed. Found once; while there is none, each
/// conversion looks again.
async fn ffmpeg() -> Option<Encoder> {
    static FOUND: Mutex<Option<Encoder>> = Mutex::new(None);
    if let Some(found) = FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(found);
    }
    // FLICK_FFMPEG, when set, names the FFmpeg to use; probe reads it.
    let chosen = std::env::var_os(transcode::FFMPEG_VARIABLE).is_some_and(|v| !v.is_empty());
    let beside_flick = if chosen {
        None
    } else {
        tokio::task::spawn_blocking(|| flick_fetch::ffmpeg::find(None))
            .await
            .ok()
            .flatten()
    };
    let found = transcode::probe(beside_flick.as_deref()).await?;
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
    Some(found)
}

/// libmpv encoder options for a converted stream from `from` seconds:
/// HLS in 4-second segments of H.264 with a keyframe every 2 seconds, and
/// AAC, each segment written whole before the playlist names it.
pub fn converted_options(from: f64) -> Vec<(&'static str, String)> {
    let mac = cfg!(target_os = "macos");
    vec![
        ("start", format!("{:.3}", from.max(0.))),
        ("of", "hls".into()),
        (
            "ofopts",
            "hls_time=4,hls_list_size=0,hls_playlist_type=event,hls_flags=temp_file+independent_segments"
                .into(),
        ),
        (
            "ovc",
            if mac { "h264_videotoolbox" } else { "libx264" }.into(),
        ),
        (
            "ovcopts",
            if mac {
                "b=6M,maxrate=8M,g=60,profile=high"
            } else {
                "preset=veryfast,crf=21,g=60,profile=high"
            }
            .into(),
        ),
        ("oac", "aac".into()),
        ("oacopts", "b=192k".into()),
    ]
}

/// The first address to serve from, and the runtime and server, which
/// also answers `routes`.
fn serve(
    routes: Router,
) -> Result<(
    std::net::Ipv4Addr,
    Vec<std::net::Ipv4Addr>,
    tokio::runtime::Runtime,
    flick_cast::MediaServer,
)> {
    let addresses = crate::web_remote::addresses();
    let first = *addresses
        .first()
        .context(tr("This computer has no network address to stream from"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("flick-stream-out")
        .enable_all()
        .build()
        .context(tr("Start the stream's runtime"))?;
    let server = runtime.block_on(flick_cast::MediaServer::start_with(0, routes))?;
    Ok((first, addresses, runtime, server))
}

fn every_address(url: &str, first: std::net::Ipv4Addr, all: &[std::net::Ipv4Addr]) -> Vec<String> {
    let first = first.to_string();
    all.iter()
        .map(|address| url.replacen(&first, &address.to_string(), 1))
        .collect()
}

impl StreamOut {
    /// Streams the file at `path`. `page` is what a browser's player page
    /// shows; the conversion for browsers that can't play it is added here.
    pub fn start(path: &Path, mut page: BrowserPage) -> Result<Self> {
        let conversion = Arc::new(Conversion {
            path: path.to_owned(),
            token: OnceLock::new(),
            ready: tokio::sync::OnceCell::new(),
        });
        let (first, addresses, runtime, server) = serve(conversion.routes())?;
        let served = runtime.block_on(server.serve_file(path, first))?;
        let _ = conversion.token.set(served.token.clone());
        page.converted = Some(Conversion::playlist(&served.token));
        runtime.block_on(server.set_page(&served.token, page));
        Ok(Self {
            urls: every_address(&served.url, first, &addresses),
            runtime: Some(runtime),
            _server: server,
            converted: false,
            cancel: None,
            _folder: None,
            conversion: Some(conversion),
        })
    }

    /// Streams `input`, a file or a stream address, converted from `from`
    /// seconds, titled `title` in a browser. Blocks until the first segment
    /// is written, so the link plays at once; run it off the interface's
    /// thread.
    pub fn start_converted(input: &str, from: f64, title: String) -> Result<Self> {
        let folder = tempfile::Builder::new()
            .prefix("flick-stream-")
            .tempdir()
            .context(tr("Make a folder for the stream"))?;
        let playlist = folder.path().join("stream.m3u8");
        let cancel = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(std::sync::Mutex::new(None::<String>));
        {
            let input = input.to_owned();
            let playlist = playlist.clone();
            let cancel = cancel.clone();
            let failed = failed.clone();
            std::thread::Builder::new()
                .name("flick-stream-encode".into())
                .spawn(move || {
                    let options = converted_options(from);
                    let options: Vec<(&str, &str)> = options
                        .iter()
                        .map(|(name, value)| (*name, value.as_str()))
                        .collect();
                    if let Err(error) =
                        crate::playback::encode(&input, &playlist, &options, &cancel, &mut |_| {})
                        && !cancel.load(Ordering::Relaxed)
                    {
                        tracing::warn!(error = %format!("{error:#}"), "Converted stream stopped");
                        *failed.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(format!("{error:#}"));
                    }
                })
                .context(tr("Start the stream's encoder"))?;
        }
        let ready = Instant::now() + Duration::from_secs(30);
        loop {
            if std::fs::read_to_string(&playlist).is_ok_and(|text| text.contains("#EXTINF")) {
                break;
            }
            if let Some(error) = failed.lock().unwrap_or_else(|e| e.into_inner()).take() {
                bail!(trf(
                    "Could not convert this video for streaming. {0}",
                    &[&error]
                ));
            }
            if Instant::now() > ready {
                cancel.store(true, Ordering::Relaxed);
                bail!(tr("The converted stream didn't start in 30 seconds"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let (first, addresses, runtime, server) = match serve(Router::new()) {
            Ok(serving) => serving,
            Err(error) => {
                cancel.store(true, Ordering::Relaxed);
                return Err(error);
            }
        };
        let served = match runtime.block_on(server.serve_folder(folder.path(), first)) {
            Ok(served) => served,
            Err(error) => {
                cancel.store(true, Ordering::Relaxed);
                return Err(error);
            }
        };
        runtime.block_on(server.set_page(
            &served.token,
            BrowserPage {
                title,
                ..BrowserPage::default()
            },
        ));
        Ok(Self {
            urls: every_address(&format!("{}/stream.m3u8", served.url), first, &addresses),
            runtime: Some(runtime),
            _server: server,
            converted: true,
            cancel: Some(cancel),
            _folder: Some(folder),
            conversion: None,
        })
    }
}

impl Drop for StreamOut {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(runtime) = self.runtime.take() {
            // Stop the browsers' FFmpeg runs and remove their segments
            // before the runtime goes.
            if let Some(Some(converter)) = self.conversion.as_ref().and_then(|c| c.ready.get()) {
                let hls = converter.hls.clone();
                runtime.block_on(async {
                    let _ = tokio::time::timeout(Duration::from_secs(2), hls.shutdown()).await;
                });
            }
            runtime.shutdown_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video converted as it streams: the playlist names H.264/AAC
    /// MPEG-TS segments, served over HTTP, from the asked-for moment.
    #[test]
    #[ignore = "requires native libmpv and FLICK_TEST_VIDEO"]
    fn real_converted_stream_serves_hls_segments() -> Result<()> {
        if crate::web_remote::addresses().is_empty() {
            return Ok(());
        }
        let clip = std::env::var("FLICK_TEST_VIDEO")?;
        let started = Instant::now();
        let stream = StreamOut::start_converted(&clip, 2., "Clip".into())?;
        eprintln!("first segment after {:?}", started.elapsed());
        assert!(stream.converted);
        let url = stream.urls[0].clone();
        assert!(url.ends_with("/stream.m3u8"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let client = reqwest::Client::new();
        let playlist = runtime.block_on(async { client.get(&url).send().await?.text().await })?;
        assert!(playlist.starts_with("#EXTM3U"), "{playlist}");
        let segment = playlist
            .lines()
            .find(|line| line.ends_with(".ts"))
            .context("no segment in the playlist")?;
        let base = url.trim_end_matches("stream.m3u8");
        let bytes = runtime.block_on(async {
            client
                .get(format!("{base}{segment}"))
                .send()
                .await?
                .bytes()
                .await
        })?;
        // MPEG-TS: 188-byte packets, each starting with 0x47.
        assert!(bytes.len() >= 188 * 10, "{} bytes", bytes.len());
        assert_eq!(bytes[0], 0x47);
        assert_eq!(bytes[188], 0x47);
        drop(stream);
        Ok(())
    }

    /// A file no browser plays (MPEG-4 Part 2 and MP2 in AVI): a browser
    /// opening the link gets the player page, which names a conversion;
    /// FFmpeg makes its segments as they're asked for, and stops when
    /// streaming does.
    #[test]
    #[ignore = "requires FFmpeg"]
    fn real_browsers_get_a_page_and_a_conversion_they_can_play() -> Result<()> {
        if crate::web_remote::addresses().is_empty() {
            return Ok(());
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let encoder = runtime
            .block_on(ffmpeg())
            .context("no FFmpeg with an H.264 encoder")?;
        let folder = tempfile::tempdir()?;
        let clip = folder.path().join("Old Home Video.avi");
        let made = std::process::Command::new(&encoder.ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=640x360:rate=25",
            ])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
            .args(["-t", "10", "-c:v", "mpeg4", "-c:a", "mp2"])
            .arg(&clip)
            .status()?;
        assert!(made.success());

        let stream = StreamOut::start(
            &clip,
            BrowserPage {
                title: "Old Home Video".into(),
                video_codec: Some("mpeg4".into()),
                audio_codec: Some("mp2".into()),
                converted: None,
            },
        )?;
        let url = stream.urls[0].clone();
        let base = url.split("/media/").next().unwrap().to_owned();
        let client = reqwest::Client::builder().no_proxy().build()?;
        let page = runtime.block_on(async {
            client
                .get(&url)
                .header("sec-fetch-dest", "document")
                .send()
                .await?
                .text()
                .await
        })?;
        let config = page
            .split_once(r#"id="flick-config">"#)
            .and_then(|(_, rest)| rest.split_once("</script>"))
            .context("no configuration in the page")?
            .0;
        let config: serde_json::Value = serde_json::from_str(config)?;
        assert_eq!(config["title"], "Old Home Video");
        assert_eq!(config["unplayable"], true);
        let playlist_path = config["converted"].as_str().context("no conversion")?;
        let token = url.rsplit('/').next().unwrap();
        assert_eq!(playlist_path, format!("/v1/hls/{token}/1080p/index.m3u8"));

        let get = |path: String| {
            runtime.block_on(async {
                let response = client.get(format!("{base}{path}")).send().await?;
                let status = response.status();
                Ok::<_, reqwest::Error>((status, response.bytes().await?))
            })
        };
        // Another token sets nothing up.
        let (status, _) = get("/v1/hls/0123/1080p/index.m3u8".into())?;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND);

        let started = Instant::now();
        let (status, playlist) = get(playlist_path.to_owned())?;
        assert_eq!(
            status,
            reqwest::StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&playlist)
        );
        let playlist = String::from_utf8(playlist.to_vec())?;
        assert!(playlist.contains("#EXT-X-PLAYLIST-TYPE:VOD"), "{playlist}");
        assert!(playlist.contains("#EXT-X-ENDLIST"), "{playlist}");
        let dir = playlist_path.trim_end_matches("index.m3u8");
        let (status, init) = get(format!("{dir}init.mp4"))?;
        assert_eq!(
            status,
            reqwest::StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&init)
        );
        assert_eq!(&init[4..8], b"ftyp");
        // A seek into the middle restarts FFmpeg there.
        let (status, segment) = get(format!("{dir}1.m4s"))?;
        assert_eq!(
            status,
            reqwest::StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&segment)
        );
        assert!(
            segment.windows(4).any(|window| window == b"moof"),
            "{} bytes",
            segment.len()
        );
        eprintln!("playlist and a segment after {:?}", started.elapsed());

        let jobs = std::env::temp_dir();
        drop(stream);
        let left = std::fs::read_dir(&jobs)?
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("flick-browser-")
            })
            .filter(|entry| std::fs::read_dir(entry.path()).is_ok_and(|mut d| d.next().is_some()))
            .count();
        assert_eq!(left, 0, "conversion segments left behind");
        Ok(())
    }

    #[test]
    fn the_file_is_served_at_every_address_until_dropped() -> Result<()> {
        if crate::web_remote::addresses().is_empty() {
            return Ok(());
        }
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("clip.mp4");
        std::fs::write(&path, b"0123456789")?;
        let stream = StreamOut::start(&path, BrowserPage::default())?;
        assert!(!stream.urls.is_empty());
        let url = stream.urls[0].clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let body = runtime.block_on(async {
            reqwest::Client::new()
                .get(&url)
                .header("Range", "bytes=2-5")
                .send()
                .await?
                .bytes()
                .await
        })?;
        assert_eq!(&body[..], b"2345");
        drop(stream);
        Ok(())
    }
}
