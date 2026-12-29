//! Network streams libmpv plays itself, as in VLC's Open Network Stream:
//! RTSP cameras, RTMP and RTP feeds, UDP and multicast IPTV, MMS, FTP,
//! WebDAV, IPFS, and Blu-ray discs. Web pages and direct `http(s)` links
//! go through `flick_fetch::web_link` instead, which knows yt-dlp's sites.

/// URL schemes Flick plays, beyond `http` and `https`: those in this
/// libmpv's `protocol-list`, and SRT, which Flick receives itself (see
/// `srt_relay`). SMB shares play once mounted from Network.
pub const SCHEMES: &[&str] = &[
    "srt", "rtsp", "rtsps", "rtmp", "rtmps", "rtmpe", "rtmpt", "rtmpte", "rtmpts", "rtp", "srtp",
    "udp", "udplite", "tcp", "mms", "mmsh", "mmst", "ftp", "ftps", "dav", "davs", "webdav",
    "webdavs", "ipfs", "ipns", "dvb", "bd", "bluray", "cdda", "av", "avdevice", "archive",
];

/// URL schemes that may be placed in and reopened from the play queue.
/// Excludes local disc, capture, archive, and file schemes (`dvb`, `bd`,
/// `bluray`, `cdda`, `av`, `avdevice`, `archive`, `dvd`, `file`).
pub const QUEUEABLE_SCHEMES: &[&str] = &[
    "http", "https", "srt", "rtsp", "rtsps", "rtmp", "rtmps", "rtmpe", "rtmpt", "rtmpte", "rtmpts",
    "rtp", "srtp", "udp", "udplite", "tcp", "mms", "mmsh", "mmst", "ftp", "ftps", "dav", "davs",
    "webdav", "webdavs", "ipfs", "ipns",
];

/// Whether `scheme` is a remote stream scheme that can be queued and reopened
/// from the play queue or playlists.
pub fn is_queueable_scheme(scheme: &str) -> bool {
    QUEUEABLE_SCHEMES
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
}

/// Whether `url` is a queueable remote stream URL.
pub fn is_queueable_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    is_queueable_scheme(scheme) && !rest.is_empty() && !url.contains('\0')
}

/// The stream URL in `text`, when it is one: a known scheme with something
/// after `://`, no spaces, and no NUL.
pub fn network_stream(text: &str) -> Option<&str> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://")?;
    let known = SCHEMES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(scheme));
    (known && !rest.is_empty() && !text.contains(char::is_whitespace) && !text.contains('\0'))
        .then_some(text)
}

/// A short title for a stream: its scheme and host, such as
/// `RTSP · camera.local`, since a stream has no file name.
pub fn title(url: &str) -> String {
    // A file inside an archive is named after itself.
    if let Some((_, entry)) = url
        .strip_prefix("archive://")
        .and_then(|rest| rest.rsplit_once('|'))
    {
        return entry
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(entry)
            .to_owned();
    }
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default();
    if host.is_empty() {
        scheme.to_uppercase()
    } else {
        format!("{} · {host}", scheme.to_uppercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_schemes_are_streams_and_others_are_not() {
        for url in [
            "rtsp://camera.local:554/stream1",
            "RTMP://live.example.com/app/key",
            "udp://@239.0.0.1:1234",
            "  mms://media.example.com/feed  ",
            "ftp://files.example.com/clip.mkv",
            "bd:///Volumes/MOVIE",
        ] {
            assert!(network_stream(url).is_some(), "{url}");
        }
        for text in [
            "https://example.com/video.mp4",
            "magnet:?xt=urn:btih:abc",
            "file:///etc/passwd",
            "rtsp://",
            "rtsp://host/a b",
            "sintel trailer",
            "smb://server/share",
        ] {
            assert!(network_stream(text).is_none(), "{text}");
        }
        assert_eq!(
            network_stream(" udp://@239.0.0.1:1234 "),
            Some("udp://@239.0.0.1:1234")
        );
    }

    #[test]
    fn titles_name_the_scheme_and_host_without_credentials() {
        assert_eq!(
            title("rtsp://admin:secret@cam.local:554/live"),
            "RTSP · cam.local:554"
        );
        assert_eq!(title("udp://@239.0.0.1:1234"), "UDP · 239.0.0.1:1234");
        assert_eq!(title("bd:///Volumes/MOVIE"), "BD");
        assert_eq!(
            title("archive:///Users/a/clips.zip|/Season 1/Episode 2.mkv"),
            "Episode 2.mkv"
        );
    }

    #[test]
    fn queueable_schemes_and_urls_allow_remote_streams_and_reject_local_schemes() {
        for scheme in [
            "http", "https", "HTTP", "srt", "SRT", "tcp", "rtsp", "rtsps", "rtmp", "rtmps", "rtp",
            "srtp", "udp", "udplite", "mms", "mmsh", "mmst", "ftp", "ftps", "dav", "davs",
            "webdav", "webdavs", "ipfs", "ipns",
        ] {
            assert!(is_queueable_scheme(scheme), "{scheme}");
        }
        for scheme in [
            "file",
            "dvd",
            "bd",
            "bluray",
            "cdda",
            "av",
            "avdevice",
            "archive",
            "dvb",
            "javascript",
            "",
        ] {
            assert!(!is_queueable_scheme(scheme), "{scheme}");
        }
        for url in [
            "http://example.com/clip.mp4",
            "https://example.com/clip.mp4",
            "srt://ingest.example.com:9000",
            "TCP://stream.example.com:1234",
            "rtsp://camera.local:554/stream1",
            "ftps://files.example.com/clip.mkv",
            "davs://cloud.example.com/video.mp4",
        ] {
            assert!(is_queueable_url(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "dvd:///Volumes/MOVIE",
            "bd:///Volumes/MOVIE",
            "bluray:///Volumes/MOVIE",
            "cdda:///dev/cdrom",
            "av://lavfi:anullsrc",
            "avdevice://dshow:video=Cam",
            "archive:///Users/a/clips.zip|/ep1.mkv",
            "dvb://channel",
            "javascript://alert(1)",
            "https://",
            "srt://",
            "http://example.com/bad\0url",
            "not-a-url",
        ] {
            assert!(!is_queueable_url(url), "{url}");
        }
    }
}
