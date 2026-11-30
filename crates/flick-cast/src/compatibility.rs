/// Whether the Default Media Receiver can play a container and codec combination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Compatibility {
    /// The combination is a standard direct-play format.
    Direct,
    /// Direct playback requires a receiver with the relevant HEVC or AV1 support.
    DeviceDependent,
    /// Use a supported container and codecs before sending the media.
    Transcode,
}

/// Classifies common Cast formats using container extensions or MIME types and
/// codec names such as `h264`, `vp9`, and `aac`. Pass `None` for an absent stream.
///
/// Video profile, resolution, and bitrate limits vary by device. Some
/// combinations marked for conversion only need a container remux.
pub fn cast_compatible(
    container: &str,
    video_codec: Option<&str>,
    audio_codec: Option<&str>,
) -> Compatibility {
    use Compatibility::{DeviceDependent, Direct, Transcode};

    let container = normalize(container);
    let video = video_codec.map(normalize);
    let audio = audio_codec.map(normalize);
    let video = video.as_deref();
    let audio = audio.as_deref();

    match (container.as_str(), video, audio) {
        ("mp4" | "m4v" | "m4a" | "video/mp4" | "audio/mp4", video, None | Some("aac" | "mp3")) => {
            match video {
                None if audio.is_some() => Direct,
                Some("h264" | "avc" | "avc1") => Direct,
                Some("hevc" | "h265" | "hev1" | "hvc1" | "av1" | "av01") => DeviceDependent,
                _ => Transcode,
            }
        }
        ("webm" | "video/webm" | "audio/webm", video, None | Some("opus" | "vorbis")) => {
            match video {
                None if audio.is_some() => Direct,
                Some("vp8" | "vp08" | "vp9" | "vp09") => Direct,
                Some("av1" | "av01") => DeviceDependent,
                _ => Transcode,
            }
        }
        ("mp3" | "audio/mpeg", None, Some("mp3"))
        | ("aac" | "audio/aac", None, Some("aac"))
        | ("flac" | "audio/flac", None, Some("flac"))
        | ("ogg" | "opus" | "audio/ogg", None, Some("opus" | "vorbis" | "flac"))
        | ("wav" | "audio/wav", None, Some("pcm_s16le")) => Direct,
        _ => Transcode,
    }
}

fn normalize(value: &str) -> String {
    value.trim().trim_start_matches('.').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_direct_device_dependent_and_unsupported_formats() {
        use Compatibility::*;
        assert_eq!(cast_compatible(".MP4", Some("H264"), Some("AAC")), Direct);
        assert_eq!(
            cast_compatible("video/webm", Some("vp9"), Some("opus")),
            Direct
        );
        assert_eq!(cast_compatible("flac", None, Some("flac")), Direct);
        assert_eq!(
            cast_compatible("mp4", Some("hevc"), Some("aac")),
            DeviceDependent
        );
        assert_eq!(cast_compatible("webm", Some("av1"), None), DeviceDependent);
        assert_eq!(cast_compatible("mkv", Some("h264"), Some("aac")), Transcode);
        assert_eq!(cast_compatible("mp4", Some("h264"), Some("dts")), Transcode);
        assert_eq!(cast_compatible("mp4", None, None), Transcode);
    }
}
