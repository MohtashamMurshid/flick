//! The player page a browser gets when it opens a served link.
//!
//! A link opened in a browser's address bar gets a page with a `<video>`
//! element instead of the bytes, so the same link works in VLC, on a TV,
//! and in a browser. The page plays the original file when this browser can
//! decode its container and codecs, and otherwise an HLS conversion the
//! application offers ([`BrowserPage::converted`]). HLS plays natively where
//! the browser has it, as in Safari, and through the bundled hls.js
//! elsewhere.

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::Response,
};
use serde::Serialize;
use std::path::Path;

/// hls.js, under the Apache License 2.0; see `web/hls.js-LICENSE`.
const HLS_JS: &str = include_str!("web/hls-1.7.4.light.min.js");
/// Where the page loads hls.js from. The version is in the name, so
/// browsers may keep it.
pub(crate) const HLS_JS_PATH: &str = "/web/hls-1.7.4.light.min.js";
const PLAYER_JS: &str = include_str!("web/player.js");
pub(crate) const PLAYER_JS_PATH: &str = "/web/player.js";
/// Flick's browser player, shared with flick.mohtasham.dev/watch.
pub(crate) const FLICK_PLAYER_JS: &str = include_str!("../../../packages/player/flick-player.js");
pub(crate) const FLICK_PLAYER_JS_PATH: &str = "/web/flick-player.js";
pub(crate) const FLICK_PLAYER_CSS: &str = include_str!("../../../packages/player/flick-player.css");
pub(crate) const FLICK_PLAYER_CSS_PATH: &str = "/web/flick-player.css";
const PAGE: &str = include_str!("web/player.html");
const CONFIG_SLOT: &str = "{{config}}";

/// Scripts and styles come only from this server; hls.js plays through
/// Media Source `blob:` URLs.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; media-src 'self' blob:; worker-src blob:; connect-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

/// What the player page knows about a served file. Set it with
/// [`MediaServer::set_page`](crate::MediaServer::set_page).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserPage {
    /// Shown above the video and as the tab's title.
    pub title: String,
    /// The original's video codec as libmpv or FFmpeg names it, such as
    /// `h264`; None when it has no video, and empty when it has video in a
    /// codec that isn't known.
    pub video_codec: Option<String>,
    /// The original's audio codec, such as `aac`; None when it has no
    /// audio, and empty when the codec isn't known.
    pub audio_codec: Option<String>,
    /// An absolute path on the same server to an HLS conversion of the
    /// file, for browsers that can't play the original.
    pub converted: Option<String>,
}

/// How a browser can be asked about a file: `canPlayType(mime; codecs)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Format {
    pub mime: &'static str,
    /// RFC 6381 codec strings; None when a codec isn't known, so only the
    /// container can be asked about.
    pub codecs: Option<String>,
    /// The container or a codec is one no browser decodes.
    pub unplayable: bool,
}

/// What to ask the browser about a file with this extension and codecs.
pub(crate) fn format(path: &Path, video: Option<&str>, audio: Option<&str>) -> Format {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // Audio-only containers name their codec themselves.
    let (mime, implied) = match extension.as_str() {
        // QuickTime is the format MP4 grew from; browsers other than
        // Safari only answer for `video/mp4`.
        "mp4" | "m4v" | "mov" => ("video/mp4", false),
        "m4a" => ("audio/mp4", false),
        "webm" => ("video/webm", false),
        "mkv" => ("video/x-matroska", false),
        "ogv" => ("video/ogg", false),
        "ogg" | "oga" | "opus" => ("audio/ogg", false),
        "mp3" => ("audio/mpeg", true),
        "aac" => ("audio/aac", true),
        "flac" => ("audio/flac", true),
        "wav" => ("audio/wav", true),
        // AVI, transport and program streams, FLV, WMV, and the rest.
        _ => {
            return Format {
                mime: crate::content_type(path),
                codecs: None,
                unplayable: true,
            };
        }
    };
    if implied {
        return Format {
            mime,
            codecs: None,
            unplayable: video.is_some(),
        };
    }
    let mut codecs = Vec::new();
    let mut known = true;
    let mut unplayable = false;
    for codec in [video.map(video_codec), audio.map(audio_codec)]
        .into_iter()
        .flatten()
    {
        match codec {
            Codec::Known(name) => codecs.push(name),
            Codec::Unplayable => unplayable = true,
            Codec::Unknown => known = false,
        }
    }
    Format {
        mime,
        codecs: (known && !codecs.is_empty()).then(|| codecs.join(", ")),
        unplayable,
    }
}

enum Codec {
    Known(&'static str),
    /// No browser decodes it.
    Unplayable,
    /// Leave it to the browser to try.
    Unknown,
}

fn video_codec(name: &str) -> Codec {
    match name.to_ascii_lowercase().as_str() {
        // High profile, level 4: 1080p. Browsers answer for the codec,
        // not the level.
        "h264" | "avc" | "avc1" => Codec::Known("avc1.640028"),
        "hevc" | "h265" | "hvc1" | "hev1" => Codec::Known("hvc1.1.6.L120.90"),
        "av1" | "av01" => Codec::Known("av01.0.08M.08"),
        "vp9" | "vp09" => Codec::Known("vp09.00.40.08"),
        "vp8" | "vp08" => Codec::Known("vp8"),
        "theora" => Codec::Known("theora"),
        "mpeg1video" | "mpeg2video" | "mpeg4" | "msmpeg4v1" | "msmpeg4v2" | "msmpeg4v3" | "vc1"
        | "wmv1" | "wmv2" | "wmv3" | "h263" | "prores" | "dvvideo" | "mjpeg" | "rv30" | "rv40"
        | "flv1" | "cinepak" | "indeo5" => Codec::Unplayable,
        _ => Codec::Unknown,
    }
}

fn audio_codec(name: &str) -> Codec {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "aac" => Codec::Known("mp4a.40.2"),
        "mp3" | "mp3float" => Codec::Known("mp4a.69"),
        "opus" => Codec::Known("opus"),
        "vorbis" => Codec::Known("vorbis"),
        "flac" => Codec::Known("flac"),
        "ac3" => Codec::Known("ac-3"),
        "eac3" => Codec::Known("ec-3"),
        "alac" => Codec::Known("alac"),
        "dts" | "truehd" | "mlp" | "mp2" | "mp1" | "wmav1" | "wmav2" | "wmapro" | "cook"
        | "amr_nb" | "amr_wb" => Codec::Unplayable,
        _ if name.starts_with("pcm_") => Codec::Unplayable,
        _ => Codec::Unknown,
    }
}

/// Whether a request is a browser opening the link as a page, rather than
/// a `<video>` element, hls.js, VLC, a TV, or another program fetching it.
pub(crate) fn wants_page(headers: &HeaderMap) -> bool {
    if let Some(destination) = headers.get("sec-fetch-dest") {
        return destination.as_bytes().eq_ignore_ascii_case(b"document");
    }
    // Browsers from before Fetch Metadata ask for HTML first; media
    // players ask for anything.
    headers
        .get(header::ACCEPT)
        .and_then(|accept| accept.to_str().ok())
        .is_some_and(|accept| {
            accept.split(',').any(|item| {
                item.split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
            })
        })
}

/// The page's configuration, read by `player.js`.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Config<'a> {
    /// A file, played as it is when the browser can.
    File {
        title: &'a str,
        src: &'a str,
        mime: &'a str,
        codecs: Option<&'a str>,
        unplayable: bool,
        video: bool,
        converted: Option<&'a str>,
        hlsjs: &'static str,
    },
    /// An HLS stream the application converts as it plays.
    Stream {
        title: &'a str,
        stream: &'a str,
        hlsjs: &'static str,
    },
}

/// The player page for `config`.
pub(crate) fn page(config: &Config<'_>) -> Response {
    // The configuration sits in a JSON script block; keep `</script>` and
    // comment openers in titles from ending it.
    let json = serde_json::to_string(config)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    let mut response = Response::new(Body::from(PAGE.replacen(CONFIG_SLOT, &json, 1)));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_POLICY),
    );
    // The link's token is in the path; don't send it anywhere else.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::VARY, HeaderValue::from_static(VARY));
    response
}

/// The same URL answers with a page or the media, by these headers.
pub(crate) const VARY: &str = "Sec-Fetch-Dest, Accept";

/// `/web/{name}`: the page's scripts.
pub(crate) async fn asset(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    const SCRIPT: &str = "text/javascript; charset=utf-8";
    let (body, kind, cache) = match format!("/web/{name}").as_str() {
        HLS_JS_PATH => (HLS_JS, SCRIPT, "public, max-age=31536000, immutable"),
        PLAYER_JS_PATH => (PLAYER_JS, SCRIPT, "no-cache"),
        FLICK_PLAYER_JS_PATH => (FLICK_PLAYER_JS, SCRIPT, "no-cache"),
        FLICK_PLAYER_CSS_PATH => (FLICK_PLAYER_CSS, "text/css; charset=utf-8", "no-cache"),
        _ => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_FOUND;
            return response;
        }
    };
    let mut response = Response::new(Body::from(body));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_website_keeps_the_same_player() {
        let copies = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/website/src/player");
        for (name, shared) in [
            ("flick-player.js", FLICK_PLAYER_JS),
            ("flick-player.css", FLICK_PLAYER_CSS),
            (
                "flick-player.d.ts",
                include_str!("../../../packages/player/flick-player.d.ts"),
            ),
        ] {
            let copy = std::fs::read_to_string(copies.join(name)).unwrap_or_default();
            assert!(
                copy == shared,
                "apps/website/src/player/{name} differs from packages/player/{name}; run `npm run sync-player` in apps/website"
            );
        }
    }

    fn check(file: &str, video: Option<&str>, audio: Option<&str>) -> Format {
        format(Path::new(file), video, audio)
    }

    #[test]
    fn asks_browsers_about_the_container_and_codecs() {
        assert_eq!(
            check("Film.MP4", Some("h264"), Some("aac")),
            Format {
                mime: "video/mp4",
                codecs: Some("avc1.640028, mp4a.40.2".into()),
                unplayable: false,
            }
        );
        assert_eq!(
            check("clip.mov", Some("hevc"), None).codecs.as_deref(),
            Some("hvc1.1.6.L120.90")
        );
        assert_eq!(
            check("clip.webm", Some("vp9"), Some("opus"))
                .codecs
                .as_deref(),
            Some("vp09.00.40.08, opus")
        );
        let mkv = check("show.mkv", Some("h264"), Some("eac3"));
        assert_eq!(mkv.mime, "video/x-matroska");
        assert_eq!(mkv.codecs.as_deref(), Some("avc1.640028, ec-3"));
        assert!(!mkv.unplayable);
    }

    #[test]
    fn codecs_and_containers_no_browser_plays_are_converted() {
        assert!(check("film.mkv", Some("h264"), Some("dts")).unplayable);
        assert!(check("film.mkv", Some("h264"), Some("truehd")).unplayable);
        assert!(check("film.mp4", Some("mpeg4"), Some("mp3")).unplayable);
        assert!(check("film.mkv", Some("hevc"), Some("pcm_s24le")).unplayable);
        assert!(check("film.avi", Some("h264"), Some("aac")).unplayable);
        assert!(check("film.ts", Some("h264"), Some("aac")).unplayable);
        assert!(check("film", None, None).unplayable);
        // Cover art is left out by the caller; a real video in an MP3 isn't.
        assert!(check("song.mp3", Some("h264"), Some("mp3")).unplayable);
    }

    #[test]
    fn unknown_codecs_leave_the_browser_to_try() {
        let format = check("film.mp4", Some("h264"), Some("something-new"));
        assert_eq!(format.codecs, None);
        assert!(!format.unplayable);
        let song = check("song.flac", None, Some("flac"));
        assert_eq!(
            (song.mime, song.codecs, song.unplayable),
            ("audio/flac", None, false)
        );
    }

    #[test]
    fn only_page_loads_get_the_page() {
        let headers = |pairs: &[(&'static str, &'static str)]| {
            let mut map = HeaderMap::new();
            for (name, value) in pairs {
                map.insert(*name, HeaderValue::from_static(value));
            }
            map
        };
        assert!(wants_page(&headers(&[
            ("sec-fetch-dest", "document"),
            ("accept", "text/html,*/*;q=0.8"),
        ])));
        // A <video> element, hls.js, and Cast receivers.
        for destination in ["video", "audio", "empty", "track"] {
            let mut map = headers(&[("accept", "text/html,*/*")]);
            map.insert("sec-fetch-dest", HeaderValue::from_static(destination));
            assert!(!wants_page(&map), "{destination}");
        }
        // Older browsers, and players that send no fetch metadata.
        assert!(wants_page(&headers(&[(
            "accept",
            "application/xhtml+xml, TEXT/HTML;q=0.9"
        )])));
        assert!(!wants_page(&headers(&[("accept", "*/*")])));
        assert!(!wants_page(&headers(&[(
            "accept",
            "video/webm,video/ogg,video/*;q=0.9,*/*;q=0.5"
        )])));
        assert!(!wants_page(&HeaderMap::new()));
    }

    #[tokio::test]
    async fn titles_cannot_end_the_configuration_block() {
        let response = page(&Config::Stream {
            title: "</script><script>alert(1)</script><!--",
            stream: "/media/t/stream.m3u8",
            hlsjs: HLS_JS_PATH,
        });
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        let config = body
            .split_once(r#"<script type="application/json" id="flick-config">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let parsed: serde_json::Value = serde_json::from_str(config).unwrap();
        assert_eq!(parsed["title"], "</script><script>alert(1)</script><!--");
        assert_eq!(parsed["stream"], "/media/t/stream.m3u8");
        assert!(!body.contains(CONFIG_SLOT));
    }
}
