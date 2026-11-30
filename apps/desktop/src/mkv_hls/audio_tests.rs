//! Real checks of copied and decoded Matroska audio against FFmpeg and
//! AVFoundation, on fixtures FFmpeg generates. They use the FFmpeg on the
//! search path, which must be 9 or later: earlier versions read some MP4
//! speaker positions as unknown.

use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

const STEREO: &str = "aevalsrc=0.25*sin(2*PI*440*t)|0.25*sin(2*PI*660*t):s=48000:c=stereo:d=20";
const SURROUND: &str = "aevalsrc=0.2*sin(2*PI*440*t)|0.2*sin(2*PI*550*t)|0.2*sin(2*PI*330*t)|0.2*sin(2*PI*55*t)|0.2*sin(2*PI*880*t)|0.2*sin(2*PI*990*t):s=48000:c=5.1(side):d=20";

/// Encodes an MP3 file first and copies it in, so Matroska declares no
/// CodecDelay, as with mkvmerge's MP3.
const MP3_COPY: &[&str] = &["-c:a", "copy"];

/// A fixture name, its audio source and encoder arguments, and the sample
/// entry and channel layout Flick should serve.
type Case = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [u8; 4],
    &'static str,
);

const CASES: [Case; 13] = [
    (
        "dts",
        SURROUND,
        &["-c:a", "dca", "-strict", "-2", "-b:a", "1509k"],
        b"fpcm",
        "5.1(side)",
    ),
    (
        "truehd",
        SURROUND,
        &["-c:a", "truehd", "-strict", "-2"],
        b"ipcm",
        "5.1(side)",
    ),
    (
        "vorbis",
        STEREO,
        &["-c:a", "vorbis", "-strict", "-2"],
        b"fpcm",
        "stereo",
    ),
    (
        "mp2",
        STEREO,
        &["-c:a", "mp2", "-b:a", "192k"],
        b"fpcm",
        "stereo",
    ),
    ("flac", STEREO, &["-c:a", "flac"], b"fLaC", "stereo"),
    (
        "flac51",
        SURROUND,
        &["-c:a", "flac", "-sample_fmt", "s32"],
        b"fLaC",
        "5.1(side)",
    ),
    ("alac", STEREO, &["-c:a", "alac"], b"alac", "stereo"),
    ("mp3", STEREO, MP3_COPY, b".mp3", "stereo"),
    // FFmpeg's Matroska muxer declares LAME's priming, which is decoded away.
    (
        "mp3-priming",
        STEREO,
        &["-c:a", "libmp3lame", "-b:a", "192k"],
        b"fpcm",
        "stereo",
    ),
    ("pcm16", STEREO, &["-c:a", "pcm_s16le"], b"ipcm", "stereo"),
    ("pcm24", SURROUND, &["-c:a", "pcm_s24le"], b"ipcm", "5.1"),
    ("float", STEREO, &["-c:a", "pcm_f32le"], b"fpcm", "stereo"),
    ("pcm8", STEREO, &["-c:a", "pcm_u8"], b"ipcm", "stereo"),
];

fn run_ffmpeg(args: &[&str], output: &Path) -> Result<()> {
    let run = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error"])
        .args(args)
        .arg(output)
        .output()?;
    ensure!(
        run.status.success(),
        "{}: {}",
        output.display(),
        String::from_utf8_lossy(&run.stderr)
    );
    Ok(())
}

/// The arguments that bring in the audio from `source` (a lavfi graph)
/// for `audio`'s encoder arguments.
fn audio_input(folder: &Path, name: &str, source: &str, audio: &[&str]) -> Result<Vec<String>> {
    if audio != MP3_COPY {
        return Ok(["-f", "lavfi", "-i", source].map(String::from).to_vec());
    }
    let mp3 = folder.join(format!("{name}.mp3"));
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            source,
            "-c:a",
            "libmp3lame",
            "-b:a",
            "192k",
        ],
        &mp3,
    )?;
    Ok(vec!["-i".into(), mp3.to_string_lossy().into_owned()])
}

fn fixture(folder: &Path, name: &str, source: &str, audio: &[&str]) -> Result<PathBuf> {
    let path = folder.join(format!("{name}.mkv"));
    let input = audio_input(folder, name, source, audio)?;
    let mut args = vec!["-f", "lavfi", "-i", "testsrc2=size=320x180:rate=24"];
    args.extend(input.iter().map(String::as_str));
    args.extend_from_slice(&[
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-t",
        "20",
        "-c:v",
        "libx264",
        "-preset",
        "fast",
        "-x264-params",
        "keyint=48:min-keyint=48:scenecut=0",
    ]);
    args.extend_from_slice(audio);
    run_ffmpeg(&args, &path)?;
    Ok(path)
}

/// Every fragment, requested in order.
fn whole(mkv: &mut Mkv) -> Result<Vec<Vec<u8>>> {
    (0..mkv.index.boundaries.len())
        .map(|number| mkv.fragment(number))
        .collect()
}

/// FFmpeg's decode of a file's first audio track as interleaved floats,
/// with MPEG audio Layer II through the float decoder Flick uses.
fn decode(path: &Path) -> Result<Vec<f32>> {
    let layer2 = probe(path, "codec_name")? == "mp2";
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error"])
        .args(if layer2 {
            &["-c:a", "mp2float"][..]
        } else {
            &[]
        })
        .arg("-i")
        .arg(path)
        .args(["-map", "0:a:0", "-f", "f32le", "-"])
        .output()?;
    ensure!(
        output.status.success(),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect())
}

fn probe(path: &Path, entry: &str) -> Result<String> {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries"])
        .arg(format!("stream={entry}"))
        .args(["-of", "csv=p=0"])
        .arg(path)
        .output()?;
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

/// Copied codecs reach AVPlayer bit for bit and decoded ones as PCM, cut at
/// segment boundaries so that segments requested in any order join
/// exactly, sample for sample as FFmpeg decodes the Matroska file.
#[test]
#[ignore = "generates fixtures with FFmpeg 9 and decodes with libavcodec 63 (set FLICK_MPV_LIBRARY beside it)"]
fn real_audio_is_copied_or_decoded_and_cut_exactly() -> Result<()> {
    let folder = tempfile::tempdir()?;
    for (name, source, audio, codec, layout) in CASES {
        let path = fixture(folder.path(), name, source, audio)?;
        let mut mkv = Mkv::open(&path).with_context(|| name.to_owned())?;
        assert_eq!(&mkv.audio.codec, codec, "{name}");
        assert!(mkv.index.boundaries.len() >= 4, "{name}: needs segments");
        let init = mp4::init(&mkv.video, &mkv.audio, mkv.audio_start);
        let forward = whole(&mut mkv)?;
        // Backwards, each request starts a new decoding run.
        let mut backward: Vec<_> = (0..forward.len())
            .rev()
            .map(|number| mkv.fragment(number))
            .collect::<Result<_>>()?;
        backward.reverse();
        assert!(forward == backward, "{name}: fragments depend on order");
        // A seek: the middle segment, then the rest in order.
        let middle = forward.len() / 2;
        for (number, fragment) in forward.iter().enumerate().skip(middle) {
            assert!(
                mkv.fragment(number)? == *fragment,
                "{name}: segment {number} after a seek"
            );
        }
        let served = folder.path().join(format!("{name}.mp4"));
        std::fs::write(&served, [vec![init.clone()], forward].concat().concat())?;
        if let Some(dump) = std::env::var_os("FLICK_AUDIO_TEST_DUMP") {
            std::fs::copy(&served, Path::new(&dump).join(format!("{name}.mp4")))?;
        }
        // Every frame of every track decodes without an error.
        let frames = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "frame=media_type",
                "-of",
                "csv=p=0",
            ])
            .arg(&served)
            .output()?;
        ensure!(
            frames.status.success() && frames.stderr.is_empty(),
            "{name}: {}",
            String::from_utf8_lossy(&frames.stderr)
        );
        assert_eq!(probe(&served, "channel_layout")?, layout, "{name}");
        let ours = decode(&served)?;
        let theirs = decode(&path)?;
        let channels = usize::from(mkv.audio.channels);
        // Where FFmpeg's first sample sits in ours: the time the timeline
        // was shifted by, from where the served audio starts (decoded
        // audio starts with the video), give or take what millisecond
        // timestamps can't pin down (a few samples for TrueHD's frames).
        let served_start: f64 = probe(&served, "start_time")?.parse()?;
        let expected = crate::audio_transcode::ticks(mkv.shift, mkv.audio.rate)
            - (served_start * f64::from(mkv.audio.rate)).round() as i64;
        let window = 48_000 * channels;
        let matches = |shift: i64| {
            let skip = 48_000 * channels;
            let from = usize::try_from(skip as i64 + shift * channels as i64).unwrap();
            ours[from..from + window]
                .iter()
                .zip(&theirs[skip..skip + window])
                .all(|(a, b)| (a - b).abs() <= 1e-6)
        };
        let shift = (expected - 48..=expected + 48)
            .find(|&shift| matches(shift))
            .with_context(|| format!("{name}: no alignment with FFmpeg's decode"))?;
        assert!(
            (shift - expected).abs() <= 8,
            "{name}: {shift} samples, not {expected}"
        );
        let offset = usize::try_from(shift)? * channels;
        // Decoded audio has silence before it, but for up to a millisecond
        // of encoder priming that Matroska's rounded times can't place
        // exactly. Copied audio keeps its priming (MP3's), as it was.
        assert!(
            mkv.decoded.is_none()
                || ours[..offset.saturating_sub(48 * channels)]
                    .iter()
                    .all(|&sample| sample == 0.),
            "{name}: audio before its start"
        );
        let ours = &ours[offset..];
        // Copied audio also keeps the encoder's end padding that FFmpeg
        // trims from Matroska (MP3's, under a frame).
        let extra = ours.len() as i64 - theirs.len() as i64;
        assert!(
            extra == 0 || mkv.decoded.is_none() && (0..2048 * channels as i64).contains(&extra),
            "{name}: {extra} more samples than FFmpeg"
        );
        let worst = ours
            .iter()
            .zip(&theirs)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f32::max);
        assert!(worst <= 1e-6, "{name}: differs from FFmpeg by {worst}");
        eprintln!(
            "{name}: {} served as {}, {shift} samples in ({} expected), identical",
            mkv.tracks
                .iter()
                .find(|t| t.kind == "audio")
                .and_then(|t| t.codec.clone())
                .unwrap_or_default(),
            String::from_utf8_lossy(&mkv.audio.codec),
            expected
        );
    }
    Ok(())
}

/// AVPlayer plays each fixture through the HLS server, with its audio
/// track enabled, then seeks and plays on.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives macOS AVPlayer in real time on FFmpeg fixtures with libavcodec 63"]
fn real_avplayer_plays_copied_and_decoded_audio() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    for (name, source, audio, _, _) in CASES {
        let path = fixture(folder.path(), name, source, audio)?;
        super::tests::check_avplayer(&tester, &path).with_context(|| name.to_owned())?;
    }
    let webm = folder.path().join("vp9-vorbis.webm");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
            "-f",
            "lavfi",
            "-i",
            STEREO,
            "-t",
            "10",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-g",
            "60",
            "-c:a",
            "vorbis",
            "-strict",
            "-2",
        ],
        &webm,
    )?;
    assert_eq!(Mkv::open(&webm)?.audio.codec, *b"fpcm");
    super::tests::check_avplayer(&tester, &webm)
}

const BEEP: &str = "if(between(mod(t\\,1)\\,0.5\\,0.55)\\,0.5*sin(2*PI*1000*t)\\,0)";

/// When each beep starts after a tenth of a second of quiet, from FFmpeg's
/// decode of the file, in seconds from the start of the audio.
fn beeps(path: &Path) -> Result<Vec<f64>> {
    let rate = 48_000.;
    let channels: usize = probe(path, "channels")?.parse()?;
    let start: f64 = probe(path, "start_time")?.parse()?;
    let samples = decode(path)?;
    let mut quiet = usize::MAX;
    let mut onsets = Vec::new();
    for (frame, values) in samples.chunks(channels).enumerate() {
        if values.iter().any(|value| value.abs() > 0.05) {
            if quiet > 4800 {
                onsets.push(start + frame as f64 / rate);
            }
            quiet = 0;
        } else if quiet < usize::MAX {
            quiet += 1;
        }
    }
    Ok(onsets)
}

/// A/V offset of each beep against its white frame, through AVFoundation's
/// decoders, for `fragments` of `mkv` after its init segment.
#[cfg(target_os = "macos")]
fn avfoundation_offsets(
    tool: &Path,
    folder: &Path,
    mkv: &Mkv,
    fragments: &[Vec<u8>],
) -> Result<Vec<f64>> {
    let path = folder.join("served.mp4");
    let init = mp4::init(&mkv.video, &mkv.audio, mkv.audio_start);
    std::fs::write(&path, [vec![init], fragments.to_vec()].concat().concat())?;
    let output = Command::new(tool).arg(&path).output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines = String::from_utf8(output.stdout)?;
    if let Some(dump) = std::env::var_os("FLICK_AUDIO_TEST_DUMP") {
        let name = format!(
            "sync-{}-{}.mp4",
            mkv.audio.codec.escape_ascii(),
            fragments.len()
        );
        std::fs::copy(&path, Path::new(&dump).join(name))?;
    }
    let times = |kind: &str| -> Vec<f64> {
        lines
            .lines()
            .filter_map(|line| line.strip_prefix(kind)?.trim().parse().ok())
            .collect()
    };
    let (audio, video) = (times("audio"), times("video"));
    ensure!(
        !audio.is_empty() && audio.len() == video.len(),
        "{} beeps for {} flashes",
        audio.len(),
        video.len()
    );
    Ok(audio.iter().zip(&video).map(|(a, v)| a - v).collect())
}

/// Each beep starts on its white frame through AVFoundation as it does
/// through FFmpeg (libmpv's decoders) on the Matroska file, within a
/// millisecond, from the start and after a seek.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "generates beep-and-flash fixtures with FFmpeg 9 and decodes them with AVFoundation and libavcodec 63"]
fn real_beeps_stay_on_their_flashes() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tool = folder.path().join("av-sync");
    let compile = Command::new("xcrun")
        .args(["swiftc", "-O", "-o"])
        .arg(&tool)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/av_sync.swift"))
        .output()?;
    ensure!(
        compile.status.success(),
        "swiftc: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let stereo = format!("aevalsrc='{BEEP}|{BEEP}':s=48000:c=stereo:d=20");
    let surround =
        format!("aevalsrc='{BEEP}|{BEEP}|{BEEP}|0|{BEEP}|{BEEP}':s=48000:c=5.1(side):d=20");
    let video = folder.path().join("flashes.mkv");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:size=320x180:rate=30,drawbox=x=0:y=0:w=iw:h=ih:color=white:t=fill:enable='eq(mod(n\\,30)\\,15)'",
            "-t",
            "20",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-x264-params",
            "keyint=60:min-keyint=60:scenecut=0",
        ],
        &video,
    )?;
    // Each case's expected difference from FFmpeg, in samples at 48 kHz.
    // Apple's MP3 decoder drops its own 529-sample delay, which FFmpeg
    // plays when Matroska declares no priming. AAC is copied as before
    // this change: without an edit list AVFoundation assumes Apple's 2112
    // samples of priming, where FFmpeg's encoder primes 1024.
    let cases: [(&str, &String, &[&str], i32); 12] = [
        (
            "dts",
            &surround,
            &["-c:a", "dca", "-strict", "-2", "-b:a", "1509k"],
            0,
        ),
        ("truehd", &surround, &["-c:a", "truehd", "-strict", "-2"], 0),
        ("vorbis", &stereo, &["-c:a", "vorbis", "-strict", "-2"], 0),
        ("mp2", &stereo, &["-c:a", "mp2", "-b:a", "192k"], 0),
        ("flac", &stereo, &["-c:a", "flac"], 0),
        ("alac", &stereo, &["-c:a", "alac"], 0),
        ("mp3", &stereo, MP3_COPY, -529),
        (
            "mp3-priming",
            &stereo,
            &["-c:a", "libmp3lame", "-b:a", "192k"],
            0,
        ),
        ("pcm24", &surround, &["-c:a", "pcm_s24le"], 0),
        ("ac3", &surround, &["-c:a", "ac3", "-b:a", "448k"], 0),
        ("eac3", &surround, &["-c:a", "eac3", "-b:a", "448k"], 0),
        (
            "aac",
            &stereo,
            &["-c:a", "aac", "-b:a", "192k"],
            1024 - 2112,
        ),
    ];
    let mut failed = Vec::new();
    for (name, source, audio, expected) in cases {
        let path = folder.path().join(format!("{name}.mkv"));
        let input = audio_input(folder.path(), name, source, audio)?;
        let mut args = vec!["-i", video.to_str().unwrap()];
        args.extend(input.iter().map(String::as_str));
        args.extend_from_slice(&["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-t", "20"]);
        args.extend_from_slice(audio);
        run_ffmpeg(&args, &path)?;
        // Through FFmpeg: white frames are at 0.5 s past each second.
        let reference: Vec<f64> = beeps(&path)?
            .iter()
            .map(|beep| beep - (beep.floor() + 0.5) + f64::from(expected) / 48_000.)
            .collect();
        let mut mkv = Mkv::open(&path)?;
        let fragments = whole(&mut mkv)?;
        let ours = avfoundation_offsets(&tool, folder.path(), &mkv, &fragments)?;
        ensure!(ours.len() == reference.len(), "{name}: beep count");
        // After a seek: the middle segment on, from a new decoding run,
        // after the first segment, which sets where each track starts.
        let middle = fragments.len() / 2;
        let seek: Vec<_> = std::iter::once(Ok(fragments[0].clone()))
            .chain((middle..fragments.len()).map(|number| mkv.fragment(number)))
            .collect::<Result<_>>()?;
        let after = avfoundation_offsets(&tool, folder.path(), &mkv, &seek)?;
        let worst = |offsets: &[f64], reference: &[f64]| {
            offsets
                .iter()
                .zip(reference)
                .map(|(ours, theirs)| (ours - theirs).abs())
                .fold(0., f64::max)
        };
        let from_start = worst(&ours, &reference);
        let from_seek = worst(&after, &reference[reference.len() - after.len()..]);
        eprintln!(
            "{name} ({}): AVFoundation {:+.2} ms, FFmpeg {:+.2} ms, {:.3} ms from the expected difference, {:.3} ms after a seek",
            mkv.audio.codec.escape_ascii(),
            ours[0] * 1e3,
            (reference[0] - f64::from(expected) / 48_000.) * 1e3,
            from_start * 1e3,
            from_seek * 1e3
        );
        if from_start > 0.0005 || from_seek > 0.0005 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "Out of sync: {failed:?}");
    Ok(())
}

#[cfg(unix)]
fn cpu_seconds() -> f64 {
    // SAFETY: getrusage fills the zeroed struct it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let seconds = |time: libc::timeval| time.tv_sec as f64 + time.tv_usec as f64 / 1e6;
    seconds(usage.ru_utime) + seconds(usage.ru_stime)
}

/// The CPU the HLS server spends on a minute of each decoded codec,
/// against the same file with the audio copied as AC-3. Run alone
/// (`--test-threads=1`): it reads the whole process's CPU time.
#[cfg(unix)]
#[test]
#[ignore = "generates minute-long fixtures with FFmpeg 9; times libavcodec 63"]
fn real_decoding_cost() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let surround = SURROUND.replace(":d=20", ":d=60");
    let stereo = STEREO.replace(":d=20", ":d=60");
    let cases: [(&str, &str, &[&str]); 4] = [
        ("ac3", &surround, &["-c:a", "ac3", "-b:a", "448k"]),
        (
            "dts",
            &surround,
            &["-c:a", "dca", "-strict", "-2", "-b:a", "1509k"],
        ),
        ("truehd", &surround, &["-c:a", "truehd", "-strict", "-2"]),
        ("vorbis", &stereo, &["-c:a", "vorbis", "-strict", "-2"]),
    ];
    for (name, source, audio) in cases {
        let path = folder.path().join(format!("{name}.mkv"));
        run_ffmpeg(
            &[
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=320x180:rate=24",
                    "-f",
                    "lavfi",
                    "-i",
                ][..],
                &[source],
                &[
                    "-map",
                    "0:v",
                    "-map",
                    "1:a",
                    "-t",
                    "60",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "ultrafast",
                ],
                audio,
            ]
            .concat(),
            &path,
        )?;
        let mut mkv = Mkv::open(&path)?;
        let before = cpu_seconds();
        let bytes: usize = whole(&mut mkv)?.iter().map(Vec::len).sum();
        let spent = cpu_seconds() - before;
        eprintln!(
            "{name}: {:.0} ms of CPU for 60 s ({:.2}% of a core), {:.1} MB served",
            spent * 1e3,
            spent / 60. * 100.,
            bytes as f64 / 1e6
        );
    }
    Ok(())
}

/// Opt-in: each MKV in `FLICK_AUDIO_SAMPLES` (colon-separated) is served
/// in order and backwards, which must agree, and written whole as an fMP4
/// to `FLICK_AUDIO_TEST_DUMP` for checking with ffprobe or AVFoundation.
/// For files FFmpeg can't encode, such as DTS-HD Master Audio and TrueHD
/// with Atmos.
#[test]
#[ignore = "reads the MKV files in FLICK_AUDIO_SAMPLES with libavcodec 63"]
fn real_samples_serve_the_same_in_any_order() -> Result<()> {
    let samples = std::env::var_os("FLICK_AUDIO_SAMPLES").context("Set FLICK_AUDIO_SAMPLES")?;
    let mut differing = Vec::new();
    for path in std::env::split_paths(&samples) {
        let mut mkv = Mkv::open(&path).with_context(|| path.display().to_string())?;
        let forward = whole(&mut mkv)?;
        let mut backward: Vec<_> = (0..forward.len())
            .rev()
            .map(|number| mkv.fragment(number))
            .collect::<Result<_>>()?;
        backward.reverse();
        let largest = forward
            .iter()
            .zip(&backward)
            .map(|(a, b)| largest_difference(&mkv.audio, a, b))
            .fold(0., f64::max);
        if largest > 0. {
            differing.push(path.display().to_string());
        }
        eprintln!(
            "{}: {} served as {} with {} channels at {} Hz, {} segments, {:.1} dBFS largest difference by order",
            path.display(),
            mkv.tracks
                .iter()
                .find(|track| track.kind == "audio" && track.selected)
                .and_then(|track| track.codec.clone())
                .unwrap_or_default(),
            mkv.audio.codec.escape_ascii(),
            mkv.audio.channels,
            mkv.audio.rate,
            forward.len(),
            20. * largest.log10()
        );
        if let Some(dump) = std::env::var_os("FLICK_AUDIO_TEST_DUMP") {
            let init = mp4::init(&mkv.video, &mkv.audio, mkv.audio_start);
            let name = path.with_extension("mp4");
            std::fs::write(
                Path::new(&dump).join(name.file_name().context("Unnamed sample")?),
                [vec![init], forward].concat().concat(),
            )?;
        }
    }
    assert!(
        differing.is_empty(),
        "Order changes the audio of {differing:?}"
    );
    Ok(())
}

/// The largest difference between two fragments' PCM, from full scale.
fn largest_difference(audio: &mp4::Audio, a: &[u8], b: &[u8]) -> f64 {
    let samples = |fragment: &[u8]| -> Vec<f64> {
        let runs: Vec<_> = fragment
            .windows(4)
            .enumerate()
            .filter_map(|(at, tag)| (tag == b"trun").then_some(at))
            .collect();
        let at = runs[1];
        let offset = u32::from_be_bytes(fragment[at + 12..at + 16].try_into().unwrap()) as usize;
        let data = fragment[offset..].as_chunks::<4>().0.iter();
        match (&audio.codec, audio.config.get(1)) {
            (b"fpcm", _) => data
                .map(|bytes| f64::from(f32::from_le_bytes(*bytes)))
                .collect(),
            (b"ipcm", Some(32)) => data
                .map(|bytes| f64::from(i32::from_le_bytes(*bytes)) / 2_147_483_648.)
                .collect(),
            _ => vec![f64::from(u8::from(a != b))],
        }
    };
    samples(a)
        .iter()
        .zip(samples(b))
        .map(|(x, y)| (x - y).abs())
        .fold(0., f64::max)
}
