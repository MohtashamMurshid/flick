use super::Device;
use crate::{playback::Track, source::Source};
use anyhow::{Context, Result, bail, ensure};
use flick_cast::{
    Compatibility, LoadRequest, MediaServer, TextTrack, cast_compatible, content_type,
};
use reqwest::Url;
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
};
use tokio::io::AsyncReadExt;

const REMOTE_UNAVAILABLE: &str =
    "This TV can't open a paired library. Keep a copy on this computer to play it on the TV.";
const WEB_UNAVAILABLE: &str = "This link isn't a direct video or audio URL the TV can open.";
const LOCAL_URL: &str =
    "This link points to this computer's loopback address. The TV can't open it.";

pub(super) enum Media {
    File(PathBuf),
    Url(Url, Option<&'static str>),
}

pub(super) fn choose_media(source: Source) -> Result<Media> {
    let url = match source {
        Source::Local(path) => return Ok(Media::File(path)),
        Source::Remote(_) => bail!(REMOTE_UNAVAILABLE),
        Source::Stream { url, .. } => Url::parse(&url).context(WEB_UNAVAILABLE)?,
    };
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        WEB_UNAVAILABLE
    );
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    let ip = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>();
    ensure!(
        !host.eq_ignore_ascii_case("localhost")
            && !host.to_ascii_lowercase().ends_with(".localhost")
            && !ip.is_ok_and(|ip| {
                let ip = ip.to_canonical();
                ip.is_loopback() || ip.is_unspecified()
            }),
        LOCAL_URL
    );
    let path = Path::new(url.path());
    let mime = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("m3u8") => Some("application/vnd.apple.mpegurl"),
        Some(ext) if ext.eq_ignore_ascii_case("mpd") => Some("application/dash+xml"),
        _ => media_type(content_type(path)),
    };
    Ok(Media::Url(url, mime))
}

fn media_type(mime: &str) -> Option<&str> {
    let mime = mime.split(';').next()?.trim();
    (mime.starts_with("video/")
        || mime.starts_with("audio/")
        || matches!(
            mime,
            "application/vnd.apple.mpegurl" | "application/x-mpegurl" | "application/dash+xml"
        ))
    .then_some(mime)
}

async fn probe_type(url: &Url) -> Result<String> {
    let response = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(4))
        .build()?
        .head(url.clone())
        .send()
        .await
        .context(WEB_UNAVAILABLE)?
        .error_for_status()
        .context(WEB_UNAVAILABLE)?;
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|mime| mime.to_str().ok())
        .and_then(media_type)
        .map(str::to_owned)
        .context(WEB_UNAVAILABLE)
}

pub(crate) struct Request {
    pub source: Source,
    pub title: String,
    pub poster: Option<PathBuf>,
    pub tracks: Vec<Track>,
    pub position: f64,
}

pub(super) async fn prepare(
    device: &Device,
    request: Request,
) -> Result<(LoadRequest, Option<MediaServer>)> {
    let media = choose_media(request.source)?;
    let cast = matches!(device, Device::Cast(_));
    let subtitle = if cast {
        subtitle_path(&media, &request.tracks).await
    } else {
        None
    };

    if cast && let Media::File(path) = &media {
        check_compatibility(path, &request.tracks)?;
    }

    let needs_server =
        matches!(media, Media::File(_)) || request.poster.is_some() || subtitle.is_some();
    let server = if needs_server {
        let address = device
            .address()
            .await
            .context("Can't find the TV's address.")?;
        let host = flick_cast::local_ipv4_for(address)
            .context("Can't find a local address to share this video with the TV.")?;
        let server = MediaServer::bind(SocketAddrV4::new(host, 0))
            .await
            .context("Can't share files with the TV.")?;
        Some((server, host))
    } else {
        None
    };

    let mut load = match media {
        Media::File(path) => {
            let (server, host) = server.as_ref().context("Missing media server")?;
            let media = server
                .serve_file(&path, *host)
                .await
                .context("Can't open the local file for the TV.")?;
            LoadRequest::new(media.url, media.content_type)
        }
        Media::Url(url, mime) => {
            let mime = match mime {
                Some(mime) => mime.to_owned(),
                None => probe_type(&url).await?,
            };
            LoadRequest::new(url.to_string(), mime)
        }
    };
    load.title = Some(request.title);
    load.current_time = request.position;
    if let Some((server, host)) = &server {
        if let Some(poster) = &request.poster {
            match serve_poster(server, poster, *host).await {
                Ok(url) => load.images.push(url),
                Err(error) => tracing::debug!(%error, "Could not share poster with TV"),
            }
        }
        if let Some((path, language)) = subtitle {
            let url = serve_subtitle(server, &path, *host)
                .await
                .context("Can't read the subtitle file. Choose a readable SRT or WebVTT file.")?;
            load.tracks.push(TextTrack {
                id: 1,
                url,
                name: "Subtitles".into(),
                language,
            });
            load.active_track_ids.push(1);
        }
    }
    Ok((load, server.map(|(server, _)| server)))
}

fn check_compatibility(path: &Path, tracks: &[Track]) -> Result<()> {
    let codec = |kind| {
        tracks
            .iter()
            .find(|t| t.kind == kind && t.selected && !t.albumart)
            .or_else(|| tracks.iter().find(|t| t.kind == kind && !t.albumart))
            .and_then(|t| t.codec.as_deref())
    };
    let container = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    let video = codec("video");
    let audio = codec("audio");
    if cast_compatible(container, video, audio) == Compatibility::Transcode {
        let container = container.to_ascii_uppercase();
        let codecs = match (video, audio) {
            (Some(video), Some(audio)) => format!(
                "{} and {}",
                video.to_ascii_uppercase(),
                audio.to_ascii_uppercase()
            ),
            (Some(codec), None) | (None, Some(codec)) => codec.to_ascii_uppercase(),
            (None, None) => String::new(),
        };
        let format = match (codecs.is_empty(), container.is_empty()) {
            (false, false) => format!("{codecs} in {container}"),
            (false, true) => codecs,
            (true, false) => format!("this {container} file"),
            (true, true) => "this file".into(),
        };
        bail!("This TV can't play {format}. Try a Cast-ready MP4 (H.264 video and AAC audio).");
    }
    Ok(())
}

async fn serve_poster(server: &MediaServer, path: &Path, host: Ipv4Addr) -> Result<String> {
    // Library posters are PNG images.
    let bytes = tokio::fs::read(path).await?;
    Ok(server.serve_bytes(bytes, "image/png", host).await?.url)
}

fn subtitle_extension(path: &Path) -> Option<&str> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| ext.eq_ignore_ascii_case("srt") || ext.eq_ignore_ascii_case("vtt"))
}

async fn subtitle_path(media: &Media, tracks: &[Track]) -> Option<(PathBuf, Option<String>)> {
    let loaded = tracks.iter().filter_map(|track| {
        let path = track.external_path.as_ref()?;
        (track.kind == "sub" && subtitle_extension(path).is_some()).then_some((track, path))
    });
    if let Some((track, path)) = loaded
        .clone()
        .find(|(track, _)| track.selected)
        .or_else(|| loaded.into_iter().next())
    {
        let language = (!track.language.is_empty()).then(|| track.language.clone());
        return Some((path.clone(), language));
    }
    let Media::File(path) = media else {
        return None;
    };
    let mut entries = tokio::fs::read_dir(path.parent()?).await.ok()?;
    let stem = path.file_stem()?.to_str()?;
    let mut candidates = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let candidate = entry.path();
        if subtitle_extension(&candidate).is_none() {
            continue;
        }
        if let Some(name) = candidate.file_stem().and_then(|stem| stem.to_str()) {
            let suffix = name.strip_prefix(stem);
            if suffix == Some("") || suffix.is_some_and(|suffix| suffix.starts_with('.')) {
                candidates.push((suffix != Some(""), candidate));
            }
        }
    }
    // Prefer an exact basename before language variants.
    candidates.sort_unstable();
    candidates.into_iter().next().map(|(_, path)| (path, None))
}

async fn serve_subtitle(server: &MediaServer, path: &Path, host: Ipv4Addr) -> Result<String> {
    const LIMIT: u64 = 5 * 1024 * 1024;
    let mut text = String::new();
    tokio::fs::File::open(path)
        .await?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .await?;
    ensure!(text.len() as u64 <= LIMIT, "Subtitle file exceeds 5 MiB");
    if subtitle_extension(path).is_some_and(|ext| ext.eq_ignore_ascii_case("srt")) {
        text = srt_to_vtt(&text).context("No SRT cues found")?;
    }
    Ok(server.serve_bytes(text, "text/vtt", host).await?.url)
}

fn srt_to_vtt(srt: &str) -> Option<String> {
    use std::fmt::Write;

    fn timestamp(value: &str) -> Option<String> {
        let (clock, millis) = value.split_once(',')?;
        let (hours, rest) = clock.split_once(':')?;
        let (minutes, seconds) = rest.split_once(':')?;
        let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        let within_minute = |text: &str| {
            text.len() == 2 && digits(text) && text.parse::<u8>().is_ok_and(|n| n < 60)
        };
        if hours.len() >= 2
            && digits(hours)
            && within_minute(minutes)
            && within_minute(seconds)
            && millis.len() == 3
            && digits(millis)
        {
            return Some(format!("{clock}.{millis}"));
        }
        None
    }

    let mut vtt = String::from("WEBVTT\n\n");
    let lines = srt
        .trim_start_matches('\u{feff}')
        .lines()
        .collect::<Vec<_>>();
    for cue in lines.split(|line| line.trim().is_empty()) {
        let Some((first, rest)) = cue.split_first() else {
            continue;
        };
        let (timing, dialogue) = if first.trim().parse::<u64>().is_ok() {
            let Some((timing, dialogue)) = rest.split_first() else {
                continue;
            };
            (timing, dialogue)
        } else {
            (first, rest)
        };
        let Some((start, end)) = timing.split_once("-->") else {
            continue;
        };
        let Some(start) = timestamp(start.trim()) else {
            continue;
        };
        let Some(end) = end.split_whitespace().next().and_then(timestamp) else {
            continue;
        };
        if !dialogue.is_empty() {
            let _ = writeln!(vtt, "{start} --> {end}\n{}\n", dialogue.join("\n"));
        }
    }
    (vtt.len() > "WEBVTT\n\n".len()).then_some(vtt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_srt_timestamps_and_preserves_multiline_dialogue() {
        let text = "\u{feff}1\r\n00:01:02,300 --> 00:01:05,001\r\n<i>Héllo, world!</i>\r\n你好\r\n \r\n00:01:05,200 --> 00:01:07,000 X1:20\r\nNext\r\n";
        assert_eq!(
            srt_to_vtt(text).unwrap(),
            "WEBVTT\n\n00:01:02.300 --> 00:01:05.001\n<i>Héllo, world!</i>\n你好\n\n00:01:05.200 --> 00:01:07.000\nNext\n\n"
        );
        assert!(srt_to_vtt("1\n00:90:00,000 --> 00:00:04,000\nBad timing").is_none());
    }

    #[test]
    fn chooses_files_and_direct_media_urls_without_network_access() {
        let stream = |url: &str| Source::Stream {
            url: url.into(),
            title: String::new(),
        };
        assert!(matches!(
            choose_media(Source::Local("clip.mp4".into())).unwrap(),
            Media::File(_)
        ));
        let Media::Url(url, Some(mime)) =
            choose_media(stream("https://media.example/Clip.MP4?sig=abc")).unwrap()
        else {
            panic!("expected a direct media URL");
        };
        assert_eq!(mime, "video/mp4");
        assert_eq!(url.query(), Some("sig=abc"));
        assert!(matches!(
            choose_media(stream("http://192.168.1.4/live")).unwrap(),
            Media::Url(_, None)
        ));
        for url in [
            "file:///a.mp4",
            "http://localhost/clip.mp4",
            "http://[::ffff:127.0.0.1]/clip.mp4",
            "https://user:pass@media.example/clip.mp4",
        ] {
            assert!(choose_media(stream(url)).is_err(), "{url}");
        }
    }

    #[test]
    fn paired_library_tokens_stay_on_the_computer() {
        let source = Source::Remote(crate::source::RemoteSource {
            server_id: "server".into(),
            server_name: "Library".into(),
            video_id: "clip".into(),
            title: "Clip".into(),
            duration: 60.,
            quality: flick_remote::protocol::Quality::Original,
            base_url: "http://192.168.1.4".into(),
            token: "private-token".into(),
        });
        assert!(
            matches!(choose_media(source), Err(error) if error.to_string() == REMOTE_UNAVAILABLE)
        );
    }

    #[test]
    fn names_the_format_when_cast_needs_a_conversion() {
        let track = Track {
            kind: "video".into(),
            selected: true,
            codec: Some("hevc".into()),
            ..Track::default()
        };
        let error =
            check_compatibility(Path::new("clip.mkv"), std::slice::from_ref(&track)).unwrap_err();
        assert!(error.to_string().contains("HEVC in MKV"));
        assert!(check_compatibility(Path::new("clip.mp4"), &[track]).is_ok());
    }
}
