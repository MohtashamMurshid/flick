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
}
