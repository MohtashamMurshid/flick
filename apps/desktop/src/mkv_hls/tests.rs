use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const FIXTURES: [&str; 4] = ["avc-aac", "hevc-ac3", "avc-eac3", "tracks"];

pub(super) fn ffmpeg_tool(name: &str) -> PathBuf {
    let local = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin").join(name));
    local
        .filter(|path| path.is_file())
        .unwrap_or_else(|| name.into())
}

fn fixture(name: &str) -> PathBuf {
    static DIRECTORY: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIRECTORY.get_or_init(|| {
        let folder = tempfile::tempdir().unwrap();
        let subtitles = folder.path().join("input.srt");
        let chapters = folder.path().join("chapters.ffmeta");
        std::fs::write(&subtitles, "1\n00:00:02,000 --> 00:00:09,000\nA subtitle from Matroska\n").unwrap();
        std::fs::write(&chapters, ";FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=5000\ntitle=First\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=5000\nEND=10000\ntitle=Second\n").unwrap();
        for (name, video, audio) in [
            ("avc-aac", "libx264", "aac"),
            ("hevc-ac3", "libx265", "ac3"),
            ("avc-eac3", "libx264", "eac3"),
            ("tracks", "libx264", "aac"),
        ] {
            let mut cmd = Command::new(ffmpeg_tool("ffmpeg"));
            cmd.args([
                "-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24",
                "-f", "lavfi", "-i", "sine=frequency=330:sample_rate=48000",
            ]);
            if name == "tracks" {
                cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-i"])
                    .arg(&subtitles).arg("-i").arg(&chapters);
            }
            cmd.args(["-map", "0:v", "-map", "1:a", "-t", "10", "-c:v", video, "-preset", "fast", "-c:a", audio]);
            if video == "libx265" {
                // x265's default open GOP, with enough keyframes to make an HLS cut.
                cmd.args(["-x265-params", "keyint=48:min-keyint=48:scenecut=0:log-level=error:pools=2"]);
            } else {
                cmd.args(["-x264-params", "open-gop=0:keyint=48:min-keyint=48:scenecut=0"]);
            }
            if matches!(audio, "ac3" | "eac3") {
                cmd.args(["-ac", "6", "-b:a", "448k"]);
            }
            if name == "tracks" {
                cmd.args([
                    "-map", "2:a", "-map", "3:s", "-map_chapters", "4", "-c:s", "srt",
                    "-disposition:a:0", "0", "-disposition:a:1", "default", "-disposition:s:0", "0",
                    "-metadata:s:a:0", "title=Other audio", "-metadata:s:s:0", "language=eng",
                ]);
            }
            let path = folder.path().join(format!("{name}.mkv"));
            let output = cmd.arg(&path).output().unwrap();
            assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        }
        folder
    }).path().join(format!("{name}.mkv"))
}

#[test]
fn audio_clock_removes_millisecond_quantization_without_filling_gaps() {
    assert_eq!(audio_time(1008, 0, 1024, 1_000_000, 48000).unwrap(), 1024);
    assert_eq!(audio_time(2064, 0, 1024, 1_000_000, 48000).unwrap(), 2048);
    assert_eq!(audio_time(2200, 0, 1024, 1_000_000, 48000).unwrap(), 2200);
}

#[tokio::test]
#[ignore = "generates local MKV fixtures with FFmpeg and decodes with ffprobe"]
async fn real_mkv_hls_fragments_decode_in_isolation() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    for name in FIXTURES {
        let mkv = Mkv::open(&fixture(name)).with_context(|| name)?;
        assert!((10. ..10.1).contains(&mkv.duration()));
        assert!((mkv.fps() - 24.).abs() < 0.001);
        assert!((0. ..0.05).contains(&mkv.time_offset()), "{name}");
        let codec: &[u8; 4] = if name == "hevc-ac3" { b"hvc1" } else { b"avc1" };
        assert_eq!(mkv.video_codec(), u32::from_be_bytes(*codec));
        assert!(mkv.bitrate > 0.);
        if name == "tracks" {
            assert_eq!(
                mkv.chapters,
                [
                    Chapter {
                        title: "First".into(),
                        time: 0.
                    },
                    Chapter {
                        title: "Second".into(),
                        time: 5.
                    }
                ]
            );
            assert_eq!(
                mkv.tracks
                    .iter()
                    .map(|t| (t.kind.as_str(), t.id, t.selected))
                    .collect::<Vec<_>>(),
                [
                    ("video", 1, true),
                    ("audio", 1, false),
                    ("audio", 2, true),
                    ("sub", 1, false)
                ]
            );
        }
        let count = mkv.index.boundaries.len();
        assert!(count >= 2, "{name}: seek test needs multiple segments");
        let server = Server::start(mkv)?;
        let root = server.url().strip_suffix("index.m3u8").unwrap();
        let renditions = server.renditions().len();
        let mut playlist = http
            .get(server.url())
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        if name == "tracks" {
            // Two AAC tracks: each an alternate rendition, the default
            // (the second) chosen first.
            assert_eq!(renditions, 2);
            assert!(playlist.contains(
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"2\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\""
            ), "{playlist}");
            assert!(playlist.contains("AUDIO=\"audio\"\nvideo.m3u8"));
            for index in 0..renditions {
                let audio = http
                    .get(format!("{root}a{index}.m3u8"))
                    .send()
                    .await?
                    .error_for_status()?
                    .text()
                    .await?;
                assert!(audio.contains(&format!("#EXT-X-MAP:URI=\"a{index}-init.mp4\"")));
                let init = http
                    .get(format!("{root}a{index}-init.mp4"))
                    .send()
                    .await?
                    .error_for_status()?
                    .bytes()
                    .await?;
                for number in (0..count).rev() {
                    let segment = http
                        .get(format!("{root}a{index}-{number}.m4s"))
                        .send()
                        .await?
                        .error_for_status()?
                        .bytes()
                        .await?;
                    let path = folder.path().join(format!("{name}-a{index}-{number}.mp4"));
                    std::fs::write(&path, [&init[..], &segment].concat())?;
                    assert_decodes_media(&path, false, true)?;
                }
            }
            assert_eq!(server.audio_requests(), [count, count]);
            playlist = http
                .get(format!("{root}video.m3u8"))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
        } else {
            assert_eq!(renditions, 0);
        }
        for tag in [
            "#EXT-X-VERSION:7",
            "#EXT-X-INDEPENDENT-SEGMENTS",
            "#EXT-X-MAP:URI=\"init.mp4\"",
            "#EXT-X-ENDLIST",
        ] {
            assert!(playlist.contains(tag));
        }
        let init = http
            .get(format!("{root}init.mp4"))
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        // Request the last fragment first to prove there is no earlier remux state.
        for number in (0..count).rev() {
            let mut buffer = init.to_vec();
            let segment = http
                .get(format!("{root}{number}.m4s"))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            buffer.extend_from_slice(&segment);
            let path = folder.path().join(format!("{name}-{number}.mp4"));
            std::fs::write(&path, buffer)?;
            assert_decodes_media(&path, true, renditions == 0)?;
        }
        let origin = reqwest::Url::parse(server.url())?;
        let no_token = origin.join("/init.mp4")?;
        assert_eq!(
            http.get(no_token).send().await?.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            http.get(format!("{root}{count}.m4s"))
                .send()
                .await?
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    Ok(())
}

pub(super) fn assert_decodes(path: &Path) -> Result<()> {
    assert_decodes_media(path, true, true)
}

/// Every frame of `path` decodes, with pictures and sound where expected.
pub(super) fn assert_decodes_media(path: &Path, video: bool, audio: bool) -> Result<()> {
    let decoded = Command::new(ffmpeg_tool("ffprobe"))
        .args([
            "-v",
            "error",
            "-show_frames",
            "-show_entries",
            "frame=media_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()?;
    ensure!(
        decoded.status.success() && decoded.stderr.is_empty(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&decoded.stderr)
    );
    let stdout = String::from_utf8(decoded.stdout)?;
    ensure!(
        (!video || stdout.lines().any(|line| line.starts_with("video")))
            && (!audio || stdout.lines().any(|line| line.starts_with("audio"))),
        "Missing decoded frames in {}",
        path.display()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn compile_avplayer_tester(folder: &Path) -> Result<PathBuf> {
    let tester = folder.join("avplayer-hls");
    let compile = Command::new("xcrun")
        .args(["swiftc", "-o"])
        .arg(&tester)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/avplayer_hls.swift"))
        .output()?;
    ensure!(
        compile.status.success(),
        "swiftc: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    Ok(tester)
}

#[cfg(target_os = "macos")]
pub(super) fn check_avplayer(tester: &Path, path: &Path) -> Result<()> {
    let server = Server::start(Mkv::open(path)?)?;
    let play = Command::new(tester).arg(server.url()).output()?;
    ensure!(
        play.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&play.stderr)
    );
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives macOS AVPlayer in real time using generated MKVs and swiftc"]
fn real_mkv_hls_avplayer_plays_seeks_and_resumes() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = compile_avplayer_tester(folder.path())?;
    for name in FIXTURES {
        check_avplayer(&tester, &fixture(name))?;
    }
    Ok(())
}

pub(super) fn run_ffmpeg(args: &[&str], input: Option<&Path>, output: &Path) -> Result<()> {
    let mut cmd = Command::new(ffmpeg_tool("ffmpeg"));
    cmd.args(["-nostdin", "-v", "error"]);
    if let Some(input) = input {
        cmd.arg("-i").arg(input);
    }
    let run = cmd.args(args).arg(output).output()?;
    ensure!(
        run.status.success(),
        "{}: {}",
        output.display(),
        String::from_utf8_lossy(&run.stderr)
    );
    Ok(())
}

fn webm_fixture(folder: &Path, video: &[&str], name: &str) -> Result<PathBuf> {
    let path = folder.join(name);
    let mut args = vec![
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=30",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:sample_rate=48000",
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-t",
        "10",
        "-g",
        "60",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
        "-chroma_sample_location",
        "left",
        "-c:a",
        "libopus",
    ];
    args.extend_from_slice(video);
    run_ffmpeg(&args, None, &path)?;
    Ok(path)
}

fn vp9_fixture(folder: &Path) -> Result<PathBuf> {
    webm_fixture(
        folder,
        &[
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-row-mt",
            "1",
        ],
        "vp9.webm",
    )
}

fn av1_fixture(folder: &Path) -> Result<PathBuf> {
    let encoders = Command::new(ffmpeg_tool("ffmpeg"))
        .args(["-hide_banner", "-encoders"])
        .output()?;
    let encoder = if String::from_utf8_lossy(&encoders.stdout).contains("libaom-av1") {
        ["-c:v", "libaom-av1", "-cpu-used", "8", "-usage", "realtime"]
    } else {
        [
            "-c:v",
            "libsvtav1",
            "-preset",
            "12",
            "-svtav1-params",
            "lp=4",
        ]
    };
    webm_fixture(folder, &encoder, "av1.webm")
}

fn atom<'a>(file: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
    let tag = file.windows(4).position(|bytes| bytes == kind).unwrap();
    let start = tag - 4;
    let size = u32::from_be_bytes(file[start..tag].try_into().unwrap()) as usize;
    &file[start..start + size]
}

#[test]
fn vorbis_is_not_a_remuxable_audio_codec() {
    assert!(codecs::supported_audio("A_OPUS"));
    assert!(codecs::supported_audio("A_AAC"));
    assert!(!codecs::supported_audio("A_VORBIS"));
}

#[test]
#[ignore = "compares generated VP9, AV1 and Opus fixtures with FFmpeg's MP4 muxer"]
fn real_webm_mp4_configs_match_ffmpeg_and_fragments_decode() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let vp9 = vp9_fixture(folder.path())?;
    let av1 = av1_fixture(folder.path())?;
    let vorbis = folder.path().join("vorbis.webm");
    run_ffmpeg(
        &[
            "-c:v",
            "copy",
            "-c:a",
            "vorbis",
            "-ac",
            "2",
            "-strict",
            "experimental",
        ],
        Some(&vp9),
        &vorbis,
    )?;
    // Vorbis can't be copied; libavcodec decodes it to float PCM.
    assert_eq!(Mkv::open(&vorbis)?.main_audio().codec, *b"fpcm");

    for (path, tag, codec, config) in [
        (&vp9, b"vp09", "vp9", b"vpcC"),
        (&av1, b"av01", "av1", b"av1C"),
    ] {
        let mut mkv = Mkv::open(path)?;
        assert_eq!(mkv.video_codec(), u32::from_be_bytes(*tag));
        assert_eq!(mkv.main_audio().codec, *b"Opus");
        assert_eq!(mkv.main_audio().delay, 6_500_000);
        assert_eq!(mkv.main_audio().seek_preroll, Some(3840));
        assert_eq!(mkv.tracks[0].codec.as_deref(), Some(codec));
        assert_eq!(mkv.tracks[1].codec.as_deref(), Some("opus"));
        let init = mkv.main_init();
        for (name, args) in [
            ("regular.mp4", &["-c", "copy", "-f", "mp4"][..]),
            (
                "fragmented.mp4",
                &[
                    "-c",
                    "copy",
                    "-movflags",
                    "frag_keyframe+empty_moov",
                    "-f",
                    "mp4",
                ],
            ),
        ] {
            let reference = folder.path().join(format!("{codec}-{name}"));
            run_ffmpeg(args, Some(path), &reference)?;
            let reference = std::fs::read(reference)?;
            for kind in [config, b"dOps"] {
                assert_eq!(atom(&init, kind), atom(&reference, kind), "{codec}-{name}");
            }
        }
        assert!(mkv.index.boundaries.len() >= 2, "{codec}");
        for number in (0..mkv.index.boundaries.len()).rev() {
            let segment = mkv.fragment(number)?;
            let roll = atom(&segment, b"sgpd");
            assert_eq!(&roll[12..16], b"roll");
            assert_eq!(&roll[24..26], &(-4_i16).to_be_bytes());
            let path = folder.path().join(format!("{codec}-{number}.mp4"));
            std::fs::write(&path, [init.as_slice(), segment.as_slice()].concat())?;
            assert_decodes(&path)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives AVPlayer on a Mac with VP9 and AV1 decoding and FFmpeg"]
fn real_webm_hls_avplayer_plays_seeks_and_resumes() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = compile_avplayer_tester(folder.path())?;
    for path in [vp9_fixture(folder.path())?, av1_fixture(folder.path())?] {
        check_avplayer(&tester, &path)?;
        let aac = path.with_extension("mkv");
        run_ffmpeg(&["-c:v", "copy", "-c:a", "aac"], Some(&path), &aac)?;
        check_avplayer(&tester, &aac)?;
    }
    Ok(())
}
