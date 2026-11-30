//! Streaming the playing video to other devices on the network, as VLC's
//! Stream output does: an HTTP link that VLC, a browser, a TV, or another
//! Flick opens, behind an unguessable token, until streaming stops.
//!
//! - **As it is**: the file, with seeking, through `flick-cast`'s server.
//! - **Converted**: H.264 and AAC in HLS, encoded from the current moment
//!   by libmpv's encoder (VideoToolbox on macOS) into a folder the server
//!   reads as it grows, for TVs and phones that can't play the original,
//!   and for streams, which have no file to serve.

use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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

/// The first address to serve from, and the runtime and server.
fn serve() -> Result<(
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
    let server = runtime.block_on(flick_cast::MediaServer::start(0))?;
    Ok((first, addresses, runtime, server))
}

fn every_address(url: &str, first: std::net::Ipv4Addr, all: &[std::net::Ipv4Addr]) -> Vec<String> {
    let first = first.to_string();
    all.iter()
        .map(|address| url.replacen(&first, &address.to_string(), 1))
        .collect()
}

impl StreamOut {
    pub fn start(path: &Path) -> Result<Self> {
        let (first, addresses, runtime, server) = serve()?;
        let served = runtime.block_on(server.serve_file(path, first))?;
        Ok(Self {
            urls: every_address(&served.url, first, &addresses),
            runtime: Some(runtime),
            _server: server,
            converted: false,
            cancel: None,
            _folder: None,
        })
    }

    /// Streams `input`, a file or a stream address, converted from `from`
    /// seconds. Blocks until the first segment is written, so the link
    /// plays at once; run it off the interface's thread.
    pub fn start_converted(input: &str, from: f64) -> Result<Self> {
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
        let (first, addresses, runtime, server) = match serve() {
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
        Ok(Self {
            urls: every_address(&format!("{}/stream.m3u8", served.url), first, &addresses),
            runtime: Some(runtime),
            _server: server,
            converted: true,
            cancel: Some(cancel),
            _folder: Some(folder),
        })
    }
}

impl Drop for StreamOut {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(runtime) = self.runtime.take() {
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
        let stream = StreamOut::start_converted(&clip, 2.)?;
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

    #[test]
    fn the_file_is_served_at_every_address_until_dropped() -> Result<()> {
        if crate::web_remote::addresses().is_empty() {
            return Ok(());
        }
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("clip.mp4");
        std::fs::write(&path, b"0123456789")?;
        let stream = StreamOut::start(&path)?;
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
