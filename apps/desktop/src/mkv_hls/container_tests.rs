//! Real files in the packet containers, generated with FFmpeg: each
//! segment must decode on its own, decoded audio must be FFmpeg's, and
//! AVPlayer must play, seek, resume and switch audio tracks.

use super::tests::{assert_decodes, ffmpeg_tool, run_ffmpeg};
use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Small fixtures: 10 s of 320×180 video with B-frames and keyframes
/// every two seconds, in each container and audio format.
fn fixtures(folder: &Path) -> Result<Vec<PathBuf>> {
    let video = folder.join("video.mkv");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
            "-t",
            "10",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-bf",
            "2",
            "-x264-params",
            "keyint=60:min-keyint=60:scenecut=0",
        ],
        None,
        &video,
    )?;
    let hevc = folder.join("hevc.mkv");
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=24",
            "-t",
            "10",
            "-c:v",
            "libx265",
            "-tag:v",
            "hvc1",
            "-x265-params",
            "keyint=48:min-keyint=48:scenecut=0:log-level=error:pools=2",
        ],
        None,
        &hevc,
    )?;
    let tone = [
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:sample_rate=48000",
        "-t",
        "10",
    ];
    let mut paths = Vec::new();
    for (name, source, extra) in [
        ("aac.ts", &video, &["-c:a", "aac"][..]),
        ("ac3.ts", &video, &["-c:a", "ac3", "-ac", "6"]),
        ("mp2.ts", &video, &["-c:a", "mp2"]),
        ("eac3.ts", &hevc, &["-c:a", "eac3", "-ac", "6"]),
        (
            "ac3.m2ts",
            &video,
            &["-c:a", "ac3", "-f", "mpegts", "-mpegts_m2ts_mode", "1"],
        ),
        (
            "wrap.ts",
            &video,
            &["-c:a", "aac", "-output_ts_offset", "95438.7"],
        ),
        (
            "mp3.avi",
            &video,
            &["-bsf:v", "h264_mp4toannexb", "-c:a", "libmp3lame"],
        ),
        (
            "ac3.avi",
            &video,
            &["-bsf:v", "h264_mp4toannexb", "-c:a", "ac3"],
        ),
        ("aac.flv", &video, &["-c:a", "aac"]),
        ("mp3.flv", &video, &["-c:a", "libmp3lame", "-ar", "44100"]),
    ] {
        let path = folder.join(name);
        let mut args = vec!["-i", source.to_str().context("Path")?];
        args.extend(tone);
        args.extend(["-map", "0:v", "-map", "1:a", "-c:v", "copy"]);
        args.extend(extra);
        run_ffmpeg(&args, None, &path)?;
        paths.push(path);
    }
    Ok(paths)
}

/// FFmpeg on the search path, which must be 9 or later (earlier versions
/// read some MP4 speaker positions as unknown), writing `output`.
fn ffmpeg(args: &[&str], output: &Path) -> Result<()> {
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

/// Six channels, each its own tone, as 5.1(side).
const SURROUND: &str = "aevalsrc=0.2*sin(2*PI*440*t)|0.2*sin(2*PI*550*t)|0.2*sin(2*PI*330*t)|0.2*sin(2*PI*55*t)|0.2*sin(2*PI*880*t)|0.2*sin(2*PI*990*t):s=48000:c=5.1(side):d=10";

/// Files whose audio is decoded for AVPlayer, generated from `video` (an
/// MKV with video only): DTS, TrueHD, Blu-ray LPCM and E-AC-3 7.1 in TS
/// and M2TS, DTS in AVI, and TS, MKV and AVI files with tracks in several
/// codecs and languages. The E-AC-3 7.1 ones need FFmpeg's FATE sample
/// `eac3/the_great_wall_7.1.eac3` in `FLICK_EAC3_SAMPLE`, since FFmpeg's
/// encoder stops at 5.1.
fn decoded_fixtures(folder: &Path, video: &Path) -> Result<Vec<PathBuf>> {
    let video = video.to_str().context("Path")?;
    let m2ts = ["-f", "mpegts", "-mpegts_m2ts_mode", "1"];
    let dts = ["-c:a", "dca", "-strict", "-2", "-b:a", "1509k"];
    let truehd = ["-c:a", "truehd", "-strict", "-2"];
    let surround = ["-f", "lavfi", "-i", SURROUND];
    let one = ["-map", "0:v", "-map", "1:a"];
    let mut cases: Vec<(&str, Vec<&str>)> = vec![
        ("dts.ts", [&surround[..], &one, &dts].concat()),
        ("dts.m2ts", [&surround[..], &one, &dts, &m2ts].concat()),
        ("truehd.ts", [&surround[..], &one, &truehd].concat()),
        (
            "truehd.m2ts",
            [&surround[..], &one, &truehd, &m2ts].concat(),
        ),
        (
            "pcm.m2ts",
            [&surround[..], &one, &["-c:a", "pcm_bluray"], &m2ts].concat(),
        ),
        (
            "dts.avi",
            [&surround[..], &one, &dts, &["-bsf:v", "h264_mp4toannexb"]].concat(),
        ),
    ];
    let stereo = "sine=frequency=330:sample_rate=48000:duration=10";
    let tracks = |container: &[&'static str]| -> Vec<&str> {
        [
            &["-f", "lavfi", "-i", stereo][..],
            &surround,
            &["-f", "lavfi", "-i", stereo],
            &["-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:a"],
            container,
        ]
        .concat()
    };
    let languages = [
        "-metadata:s:a:0",
        "language=eng",
        "-metadata:s:a:1",
        "language=deu",
        "-metadata:s:a:2",
        "language=fra",
    ];
    cases.push((
        "tracks.ts",
        tracks(
            &[
                &[
                    "-c:a:0", "aac", "-c:a:1", "dca", "-strict", "-2", "-c:a:2", "ac3",
                ][..],
                &languages,
            ]
            .concat(),
        ),
    ));
    cases.push((
        "tracks.mkv",
        tracks(
            &[
                &[
                    "-c:a:0", "aac", "-c:a:1", "truehd", "-strict", "-2", "-c:a:2", "flac",
                ][..],
                &languages,
            ]
            .concat(),
        ),
    ));
    cases.push((
        "tracks.avi",
        tracks(&[
            "-bsf:v",
            "h264_mp4toannexb",
            "-c:a:0",
            "libmp3lame",
            "-c:a:1",
            "dca",
            "-strict",
            "-2",
            "-c:a:2",
            "pcm_s16le",
        ]),
    ));
    let sample = std::env::var("FLICK_EAC3_SAMPLE").ok();
    if let Some(sample) = &sample {
        let looped = [
            "-stream_loop",
            "1",
            "-i",
            sample.as_str(),
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:a",
            "copy",
        ];
        cases.push(("eac3-71.ts", looped.to_vec()));
        cases.push(("eac3-71.m2ts", [&looped[..], &m2ts].concat()));
    }
    let mut paths = Vec::new();
    for (name, extra) in cases {
        let path = folder.join(name);
        let mut args = vec!["-i", video];
        args.extend(&extra);
        args.extend(["-c:v", "copy", "-t", "10"]);
        ffmpeg(&args, &path)?;
        paths.push(path);
    }
    Ok(paths)
}

/// Writes the init segment and fragments of `part` to `out`, after
/// checking that they are the same in order, backwards (each a new
/// decoding run), and from the middle on (a seek). Decoders that dither
/// (AC-3 and E-AC-3 fill bits they weren't sent with noise from a
/// generator seeded when they open) may differ by that noise: the largest
/// difference, in dBFS, is returned.
fn served(local: &mut Local, part: Part, out: &Path, dithers: bool) -> Result<Option<f64>> {
    let count = local.segments();
    let init = local.init(part)?;
    let forward: Vec<_> = (0..count)
        .map(|number| local.fragment(part, number))
        .collect::<Result<_>>()?;
    let mut backward: Vec<_> = (0..count)
        .rev()
        .map(|number| local.fragment(part, number))
        .collect::<Result<_>>()?;
    backward.reverse();
    let middle = count / 2;
    let seek: Vec<_> = (middle..count)
        .map(|number| local.fragment(part, number))
        .collect::<Result<_>>()?;
    std::fs::write(out, [vec![init.clone()], forward.clone()].concat().concat())?;
    if forward == backward && forward[middle..] == seek[..] {
        return Ok(None);
    }
    ensure!(dithers, "{part:?}: fragments depend on order");
    // Decoded, the differences are dither noise.
    let other = out.with_extension("backward.mp4");
    std::fs::write(&other, [vec![init], backward].concat().concat())?;
    let (a, b) = (decode(out, 0)?, decode(&other, 0)?);
    ensure!(a.len() == b.len(), "{part:?}: lengths depend on order");
    let largest = a
        .iter()
        .zip(&b)
        .map(|(a, b)| f64::from((a - b).abs()))
        .fold(0., f64::max);
    let decibels = 20. * largest.log10();
    // FFmpeg's own decode of the FATE E-AC-3 7.1 sample from a seek
    // differs from its decode from the start by -51.4 dBFS; a frame out
    // of place would differ by about the signal's level.
    ensure!(
        decibels < -45.,
        "{part:?}: order changes the sound by {decibels:.1} dBFS"
    );
    Ok(Some(decibels))
}

/// An entry ffprobe reads for a stream, or for the file.
fn probe(path: &Path, stream: &str, entry: &str) -> Result<String> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            entry,
        ])
        .args(["-of", "csv=p=0"])
        .arg(path)
        .output()?;
    Ok(String::from_utf8(output.stdout)?
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}

/// Every frame of `path` decodes without an error, with sound, and with
/// pictures when `video`.
fn decodes(path: &Path, video: bool) -> Result<()> {
    let decoded = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "frame=media_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()?;
    let stdout = String::from_utf8(decoded.stdout)?;
    ensure!(
        decoded.status.success()
            && decoded.stderr.is_empty()
            && (!video || stdout.lines().any(|line| line == "video"))
            && stdout.lines().any(|line| line == "audio"),
        "{}: {}",
        path.display(),
        String::from_utf8_lossy(&decoded.stderr)
    );
    Ok(())
}

/// FFmpeg's decode of audio stream `stream` as interleaved floats.
fn decode(path: &Path, stream: usize) -> Result<Vec<f32>> {
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args(["-map", &format!("0:a:{stream}"), "-f", "f32le", "-"])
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

/// Checks that the decoded audio in `served` is FFmpeg's decode of
/// `source_stream` in `path`, to within `tolerance`, where the timeline
/// (shifted by `offset` seconds) puts it, through to the end of the
/// file. Returns how many samples it is from where the times put it, and
/// the largest difference.
fn check_decoded(
    path: &Path,
    served: &Path,
    source_stream: usize,
    offset: f64,
    tolerance: f32,
) -> Result<(i64, f32)> {
    let rate: f64 = probe(served, "a:0", "stream=sample_rate")?.parse()?;
    let channels: usize = probe(served, "a:0", "stream=channels")?.parse()?;
    let served_start: f64 = probe(served, "a:0", "stream=start_time")?.parse()?;
    let source_start: f64 =
        probe(path, &format!("a:{source_stream}"), "stream=start_time")?.parse()?;
    // Where the source's first sample is in the served audio.
    let expected = ((source_start + offset - served_start) * rate).round() as i64;
    let ours = decode(served, 0)?;
    let theirs = decode(path, source_stream)?;
    let skip = rate as usize * channels;
    let window = rate as usize * channels / 2;
    let matches = |shift: i64| {
        let from = skip as i64 + shift * channels as i64;
        from >= 0
            && ours
                .get(from as usize..from as usize + window)
                .is_some_and(|ours| {
                    ours.iter()
                        .zip(&theirs[skip..skip + window])
                        .all(|(a, b)| (a - b).abs() <= tolerance)
                })
    };
    let Some(shift) = (expected - 48..=expected + 48).find(|&shift| matches(shift)) else {
        // The closest, for the report.
        let worst = |shift: i64| {
            let from = (skip as i64 + shift * channels as i64).max(0) as usize;
            ours.get(from..from + window).map_or(f32::INFINITY, |ours| {
                ours.iter()
                    .zip(&theirs[skip..skip + window])
                    .map(|(a, b)| (a - b).abs())
                    .fold(0., f32::max)
            })
        };
        let best = (expected - 48..=expected + 48)
            .min_by(|a, b| worst(*a).total_cmp(&worst(*b)))
            .unwrap_or(expected);
        anyhow::bail!(
            "{}: no alignment near {expected}; at {best}, {:.1} dBFS apart",
            served.display(),
            20. * f64::from(worst(best)).log10()
        );
    };
    // The whole track, to its end.
    let (ours, theirs) = if shift >= 0 {
        (&ours[shift as usize * channels..], &theirs[..])
    } else {
        (&ours[..], &theirs[(-shift) as usize * channels..])
    };
    let worst = ours
        .iter()
        .zip(theirs)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    ensure!(
        worst <= tolerance,
        "{}: differs from FFmpeg by {worst}",
        served.display()
    );
    ensure!(
        ours.len() == theirs.len(),
        "{}: {} samples where FFmpeg has {}",
        served.display(),
        ours.len() / channels,
        theirs.len() / channels
    );
    Ok((shift - expected, worst))
}

/// 10 s of 320×180 video with B-frames and a keyframe every two seconds.
fn source_video(path: &Path) -> Result<()> {
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
            "-t",
            "10",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-bf",
            "2",
            "-x264-params",
            "keyint=60:min-keyint=60:scenecut=0",
        ],
        path,
    )
}

/// Every audio track AVPlayer gets from the decoded fixtures is the same
/// cut at segment boundaries in any order, and decoded ones are FFmpeg's
/// decode of the source, sample for sample, where the times put them.
#[test]
#[ignore = "generates TS, M2TS, AVI and MKV fixtures with FFmpeg 9 and decodes with libavcodec 63 (set FLICK_MPV_LIBRARY beside it)"]
fn real_decoded_audio_matches_ffmpeg() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let video = folder.path().join("video.mkv");
    source_video(&video)?;
    for path in decoded_fixtures(folder.path(), &video)? {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut local = Local::open(&path).with_context(|| name.clone())?;
        let renditions = local.renditions();
        let codecs: Vec<_> = local
            .tracks()
            .iter()
            .filter(|track| track.kind == "audio")
            .map(|track| {
                (
                    track.codec.clone().unwrap_or_default(),
                    track.language.clone(),
                )
            })
            .collect();
        let parts: Vec<(Part, usize)> = if renditions.is_empty() {
            vec![(Part::Main, 0)]
        } else {
            renditions
                .iter()
                .enumerate()
                .map(|(index, rendition)| (Part::Audio(index), rendition.id as usize - 1))
                .collect()
        };
        // Flick's timeline starts at zero, or at Matroska's shift.
        let offset = if matches!(local, Local::Mkv(_)) {
            local.time_offset()
        } else {
            -probe(&path, "v:0", "format=start_time")?.parse::<f64>()?
        };
        let mut found = Vec::new();
        for (part, stream) in parts {
            let out = folder.path().join(format!("{name}-{stream}.mp4"));
            let dithers = matches!(codecs[stream].0.as_str(), "ac3" | "eac3");
            let noise = served(&mut local, part, &out, dithers)?;
            decodes(&out, part == Part::Main)?;
            let codec = probe(&out, "a:0", "stream=codec_name")?;
            let layout = probe(&out, "a:0", "stream=channel_layout")?;
            if codec.starts_with("pcm") {
                // FFmpeg 9.1's E-AC-3 decoder differs from 9.0's (the one
                // beside libmpv) by -91.8 dBFS on FFmpeg's 7.1 sample.
                let tolerance = if dithers { 1e-4 } else { 1e-6 };
                let (error, worst) = check_decoded(&path, &out, stream, offset, tolerance)?;
                ensure!(
                    error.abs() <= 8,
                    "{name} track {stream}: {error} samples off"
                );
                found.push(format!(
                    "{} as {codec} {layout}, {error:+} samples, {}{}",
                    codecs[stream].0,
                    if worst == 0. {
                        "identical to FFmpeg's".to_owned()
                    } else {
                        format!(
                            "within {:.1} dBFS of FFmpeg's",
                            20. * f64::from(worst).log10()
                        )
                    },
                    noise.map_or_else(String::new, |noise| format!(
                        ", dither differs by order by up to {noise:.1} dBFS"
                    ))
                ));
            } else {
                found.push(format!("{} copied", codecs[stream].0));
            }
        }
        eprintln!(
            "{name}: tracks {codecs:?}, renditions {:?}: {}",
            renditions
                .iter()
                .map(|rendition| rendition.id)
                .collect::<Vec<_>>(),
            found.join("; ")
        );
    }
    Ok(())
}

/// AVPlayer plays, seeks and resumes each decoded fixture, and switches
/// between the audio renditions of those with several tracks, asking the
/// server for each one's fragments.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives macOS AVPlayer in real time on generated TS, M2TS, AVI and MKV files with libavcodec 63"]
fn real_avplayer_plays_and_switches_decoded_audio() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    let video = folder.path().join("video.mkv");
    source_video(&video)?;
    for path in decoded_fixtures(folder.path(), &video)? {
        let server = Server::start(Local::open(&path)?)?;
        let play = Command::new(&tester).arg(server.url()).output()?;
        ensure!(
            play.status.success(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&play.stderr)
        );
        let requests = server.audio_requests();
        ensure!(
            requests.iter().all(|&count| count > 0),
            "{}: renditions asked for {requests:?}",
            path.display()
        );
        eprintln!(
            "{}: {} {requests:?}",
            path.display(),
            String::from_utf8_lossy(&play.stdout).trim()
        );
    }
    Ok(())
}

/// Without video, for files whose video Flick decodes itself, AVPlayer
/// plays, seeks and resumes the sound alone: the interlaced fixtures, and
/// the decoded ones, switching between the audio renditions of those with
/// several tracks with the default rendition as the variant. A recording
/// whose sound stops early plays to where it stops: AVPlayer stalls on a
/// fragment without sound.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives macOS AVPlayer in real time on generated TS, M2TS, AVI and MKV files with libavcodec 63"]
fn real_avplayer_plays_sound_alone_when_flick_decodes_the_video() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    let video = folder.path().join("video.mkv");
    source_video(&video)?;
    let mut paths: Vec<PathBuf> = interlaced_fixtures(folder.path())?
        .into_iter()
        .map(|(path, _)| path)
        .filter(|path| !path.to_string_lossy().ends_with("lpcm.vob"))
        .collect();
    paths.extend(
        decoded_fixtures(folder.path(), &video)?
            .into_iter()
            .filter(|path| path.extension().is_some_and(|extension| extension != "mkv")),
    );
    // 12 s of picture with 7.9 s of sound, cut every 4 s: AAC, copied,
    // and DTS, decoded.
    let mut short = Vec::new();
    for (name, audio) in [
        ("short-sound.ts", &["-c:a", "aac"][..]),
        (
            "short-dts.ts",
            &["-c:a", "dca", "-strict", "-2", "-b:a", "768k"][..],
        ),
    ] {
        let path = folder.path().join(name);
        let mut args = vec![
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=720x576:r=50,tinterlace=mode=interleave_top,setfield=tff,format=yuv420p",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=7.9",
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-x264opts",
            "tff=1:interlaced=1",
            "-g",
            "50",
        ];
        args.extend(audio);
        ffmpeg(&args, &path)?;
        paths.push(path.clone());
        short.push(path);
    }
    // The DTS file again with two of every three audio packets untimed,
    // as a PES may be without a PTS.
    let untimed = folder.path().join("short-dts-untimed.ts");
    let mut bytes = std::fs::read(&short[1])?;
    let stripped = strip_audio_pts(&mut bytes, 3);
    ensure!(
        stripped > 100,
        "Only {stripped} audio packets lost their times"
    );
    std::fs::write(&untimed, bytes)?;
    paths.push(untimed.clone());
    short.push(untimed);
    let mut switched = 0;
    for path in paths {
        let mut local = Local::open(&path)?;
        let picture = local.duration();
        local.without_video();
        ensure!(!local.has_video(), "{}: still has video", path.display());
        if short.contains(&path) {
            ensure!(
                picture > 11.5 && (7.5..=10.).contains(&local.duration()),
                "{}: {picture:.2} s of picture, served {:.2} s",
                path.display(),
                local.duration()
            );
        }
        let server = Server::start(local)?;
        let play = Command::new(&tester)
            .arg("--audio-only")
            .arg(server.url())
            .output()?;
        ensure!(
            play.status.success(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&play.stderr)
        );
        let requests = server.audio_requests();
        ensure!(
            requests.iter().all(|&count| count > 0),
            "{}: renditions asked for {requests:?}",
            path.display()
        );
        switched += usize::from(requests.len() > 1);
        eprintln!(
            "{}: {} {requests:?}",
            path.display(),
            String::from_utf8_lossy(&play.stdout).trim()
        );
    }
    ensure!(switched > 0, "No fixture had several audio tracks");
    Ok(())
}

/// Takes the PTS out of all but one in `keep` of a transport stream's
/// private-stream-1 PES headers (DTS, as FFmpeg writes it), leaving
/// stuffing bytes in its place so nothing moves. Returns how many it took.
fn strip_audio_pts(ts: &mut [u8], keep: usize) -> usize {
    let (mut seen, mut stripped) = (0, 0);
    for packet in ts.as_chunks_mut::<188>().0 {
        if packet[0] != 0x47 || packet[1] & 0x40 == 0 {
            continue;
        }
        let mut at = 4;
        if packet[3] & 0x20 != 0 {
            at += 1 + usize::from(packet[4]);
        }
        let Some(pes) = packet.get_mut(at..) else {
            continue;
        };
        // Start code, private stream 1, a PTS alone, and its 5 bytes.
        if pes.len() < 14 || pes[..4] != [0, 0, 1, 0xbd] || pes[7] & 0xc0 != 0x80 || pes[8] < 5 {
            continue;
        }
        seen += 1;
        if seen % keep == 1 {
            continue;
        }
        pes[7] &= 0x3f;
        pes[9..14].fill(0xff);
        stripped += 1;
    }
    stripped
}

/// Every fragment, last first, decodes after the init segment alone.
fn check_fragments(path: &Path, folder: &Path) -> Result<()> {
    let mut local = Local::open(path).with_context(|| path.display().to_string())?;
    ensure!(local.duration() > 1., "{}: no duration", path.display());
    let init = local.init(Part::Main)?;
    let count = local.segments();
    ensure!(count >= 2, "{}: one segment", path.display());
    for number in (0..count).rev() {
        let fragment = local.fragment(Part::Main, number)?;
        let out = folder.join(format!(
            "{}-{number}.mp4",
            path.file_stem().unwrap_or_default().to_string_lossy()
        ));
        std::fs::write(&out, [init.as_slice(), &fragment].concat())?;
        assert_decodes(&out)?;
    }
    Ok(())
}

#[test]
#[ignore = "generates MPEG-TS, M2TS, AVI and FLV fixtures with FFmpeg and decodes with ffprobe"]
fn real_containers_remux_to_fragments_that_decode_alone() -> Result<()> {
    let folder = tempfile::tempdir()?;
    for path in fixtures(folder.path())? {
        check_fragments(&path, folder.path())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_avplayer(tester: &Path, path: &Path) -> Result<()> {
    let server = Server::start(Local::open(path)?)?;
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
#[ignore = "drives macOS AVPlayer in real time on generated MPEG-TS, M2TS, AVI and FLV files"]
fn real_containers_avplayer_plays_seeks_and_resumes() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    for path in fixtures(folder.path())? {
        check_avplayer(&tester, &path)?;
    }
    Ok(())
}

/// The full-size fixtures in `FLICK_REMUX_FIXTURES`, every file in it.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "remuxes and plays every file in FLICK_REMUX_FIXTURES"]
fn fixture_folder_remuxes_and_plays() -> Result<()> {
    let Some(source) = std::env::var_os("FLICK_REMUX_FIXTURES") else {
        return Ok(());
    };
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    let _ = ffmpeg_tool("ffprobe");
    let mut entries: Vec<_> = std::fs::read_dir(source)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| remuxes(path) && !path.extension().is_some_and(|e| e == "mkv"))
        .collect();
    entries.sort();
    let mut failures = Vec::new();
    for path in entries {
        let started = std::time::Instant::now();
        let opened = Local::open(&path);
        let elapsed = started.elapsed();
        match opened {
            Err(error) => failures.push(format!("{}: {error:#}", path.display())),
            Ok(local) => {
                eprintln!(
                    "{}: opened in {} ms, {:.2} s, {} segments",
                    path.display(),
                    elapsed.as_millis(),
                    local.duration(),
                    local.segments()
                );
                if let Err(error) = check_avplayer(&tester, &path) {
                    failures.push(format!("{error:#}"));
                }
                if let Err(error) = check_own_decoder(&tester, &path, local) {
                    failures.push(format!("{}: {error:#}", path.display()));
                }
            }
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// For interlaced H.264, which Flick decodes itself: every segment decodes
/// in order with libavcodec, a picture per frame, and AVPlayer plays the
/// sound alone.
#[cfg(target_os = "macos")]
fn check_own_decoder(tester: &Path, path: &Path, mut local: Local) -> Result<()> {
    let Some(("h264", extradata)) = local.video_decoder() else {
        return Ok(());
    };
    if !local.interlaced() {
        return Ok(());
    }
    let mut decoder = crate::ffmpeg_rt::Decoder::video("h264", &extradata)?;
    let (mut times, mut fields, mut size) = (Vec::new(), 0, (0, 0));
    for number in 0..local.cuts().len() {
        for (pts, data) in local.video_frames(number)? {
            decoder.send(Some(&data), Some(pts))?;
            while let Some(picture) = decoder.receive_picture()? {
                fields += usize::from(picture.interlaced);
                size = (picture.width, picture.height);
                times.push(picture.pts.context("No time")?);
            }
        }
    }
    decoder.send(None, None)?;
    while let Some(picture) = decoder.receive_picture()? {
        fields += usize::from(picture.interlaced);
        times.push(picture.pts.context("No time")?);
    }
    let frame = (local.fps() > 0.).then(|| (1e9 / local.fps()) as i64);
    ensure!(times.len() > 1, "No pictures");
    ensure!(
        times.windows(2).all(|pair| pair[1] > pair[0]),
        "Pictures out of order"
    );
    let span = (times[times.len() - 1] - times[0]) as f64 / 1e9;
    eprintln!(
        "{}: Flick's decoder gave {} {}×{} pictures over {span:.2} s ({} as fields, frame {:?} ns)",
        path.display(),
        times.len(),
        size.0,
        size.1,
        fields,
        frame
    );
    let mut sound = Local::open(path)?;
    sound.without_video();
    let server = Server::start(sound)?;
    let play = Command::new(tester)
        .arg("--audio-only")
        .arg(server.url())
        .output()?;
    ensure!(
        play.status.success(),
        "sound alone: {}",
        String::from_utf8_lossy(&play.stderr)
    );
    Ok(())
}

/// Presentation times by stream (0 video, 1 audio) that ffprobe reads.
/// For an MP4, FFmpeg shifts B-frame video by its deepest negative
/// composition offset; the first packet, a keyframe presented at its
/// decode time, gives that shift, which is taken back out.
fn presentation_times(path: &Path, mp4: bool) -> Result<[Vec<f64>; 2]> {
    // The source's decoded frames: AVI packets have no presentation time
    // until the decoder orders them.
    let entries = if mp4 {
        "packet=stream_index,pts_time,dts_time"
    } else {
        "frame=stream_index,best_effort_timestamp_time"
    };
    let probe = Command::new(ffmpeg_tool("ffprobe"))
        .args(["-v", "error", "-show_entries", entries, "-of", "csv=p=0"])
        .arg(path)
        .output()?;
    ensure!(probe.status.success(), "ffprobe {}", path.display());
    let mut times = [Vec::new(), Vec::new()];
    let mut shift = None;
    for line in String::from_utf8(probe.stdout)?.lines() {
        let fields: Vec<&str> = line.split(',').collect();
        let (Some(stream), Some(Ok(pts))) = (
            fields.first().and_then(|s| s.parse::<usize>().ok()),
            fields.get(1).map(|t| t.parse::<f64>()),
        ) else {
            continue;
        };
        let pts = if stream == 0 && mp4 {
            let dts: f64 = fields.get(2).context("dts")?.parse()?;
            pts - *shift.get_or_insert(pts - dts)
        } else {
            pts
        };
        if let Some(list) = times.get_mut(stream) {
            list.push(pts);
        }
    }
    Ok(times)
}

/// A fixture name, its video source, video and audio encoder arguments,
/// and whether it is interlaced.
type InterlacedCase<'a> = (&'a str, &'a str, &'a [&'a str], &'a [&'a str], bool);

#[test]
#[ignore = "compares remuxed presentation times with FFmpeg reading the source files"]
fn real_containers_keep_presentation_times() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let video = folder.path().join("source.mkv");
    // B-frames in a pyramid, and a one-second GOP.
    run_ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:sample_rate=48000",
            "-t",
            "10",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-bf",
            "3",
            "-x264-params",
            "keyint=30:min-keyint=30:scenecut=0",
            "-c:a",
            "pcm_s16le",
        ],
        None,
        &video,
    )?;
    for (name, extra) in [
        ("times.ts", &["-c:a", "aac"][..]),
        (
            "times.m2ts",
            &["-c:a", "ac3", "-f", "mpegts", "-mpegts_m2ts_mode", "1"],
        ),
        (
            "times.avi",
            &["-bsf:v", "h264_mp4toannexb", "-c:a", "libmp3lame"],
        ),
        (
            "times-cbr.avi",
            &["-bsf:v", "h264_mp4toannexb", "-c:a", "ac3"],
        ),
        ("times.flv", &["-c:a", "aac"]),
    ] {
        let path = folder.path().join(name);
        let mut args = vec!["-i", video.to_str().context("Path")?, "-c:v", "copy"];
        args.extend(extra);
        run_ffmpeg(&args, None, &path)?;
        let [original_video, original_audio] = presentation_times(&path, false)?;
        let mut local = Local::open(&path)?;
        let init = local.init(Part::Main)?;
        let (mut video_times, mut audio_times) = (Vec::<f64>::new(), Vec::<f64>::new());
        for number in 0..local.segments() {
            let out = folder.path().join(format!("{name}-{number}.mp4"));
            std::fs::write(
                &out,
                [init.as_slice(), &local.fragment(Part::Main, number)?].concat(),
            )?;
            let [video, audio] = presentation_times(&out, true)?;
            video_times.extend(video);
            audio_times.extend(audio);
        }
        // Each against its own first sound, which is what keeps pictures
        // and sound together.
        let origin = |times: &[f64]| times.iter().copied().fold(f64::INFINITY, f64::min);
        let offset = origin(&original_audio);
        let own = origin(&audio_times);
        let mut original_video: Vec<f64> = original_video.iter().map(|t| t - offset).collect();
        original_video.sort_by(f64::total_cmp);
        let mut video_times: Vec<f64> = video_times.iter().map(|t| t - own).collect();
        video_times.sort_by(f64::total_cmp);
        let audio_times: Vec<f64> = audio_times.iter().map(|t| t - own).collect();
        // FFmpeg's decoder can leave out the last pictures of an AVI.
        ensure!(
            video_times.len().abs_diff(original_video.len()) <= 2,
            "{name}: {} pictures, {} in the source",
            video_times.len(),
            original_video.len()
        );
        for (remuxed, source) in video_times.iter().zip(&original_video) {
            ensure!(
                (remuxed - source).abs() < 0.0015,
                "{name}: a picture at {remuxed:.4} s is at {source:.4} s in the source"
            );
        }
        for (remuxed, source) in audio_times
            .iter()
            .zip(original_audio.iter().map(|t| t - offset))
        {
            ensure!(
                (remuxed - source).abs() < 0.0015,
                "{name}: sound at {remuxed:.4} s is at {source:.4} s in the source"
            );
        }
        ensure!(
            audio_times.len() + 2 >= original_audio.len(),
            "{name}: {} audio frames of {}",
            audio_times.len(),
            original_audio.len()
        );
    }
    Ok(())
}

/// 10 s of 720×576 interlaced video (25 frames of two fields a second,
/// from a 50 fps source that scrolls over fine horizontal lines), made
/// with FFmpeg 9: MPEG-2 in a transport stream with AC-3, an MPEG-2
/// program stream (`.mpg`) with MP2, DVD-style `.vob` files with AC-3 and
/// with LPCM, H.264 coded as MBAFF frames in a transport stream, and a
/// progressive MPEG-2 control. Each comes with whether it is interlaced.
/// x264 can't code separate field pictures (PAFF), so those are checked
/// on broadcast recordings through `FLICK_REMUX_FIXTURES`.
fn interlaced_fixtures(folder: &Path) -> Result<Vec<(PathBuf, bool)>> {
    const SOURCE: &str = "testsrc2=s=720x576:r=50,scroll=h=0.004[m];\
        color=c=black:s=720x64:r=50,drawgrid=w=720:h=4:t=2:c=white[l];\
        [m][l]overlay=0:480:shortest=1,tinterlace=mode=interleave_top,\
        setfield=tff,format=yuv420p[v]";
    const PROGRESSIVE: &str = "testsrc2=s=720x576:r=25,scroll=h=0.004,format=yuv420p[v]";
    let mpeg2 = [
        "-c:v",
        "mpeg2video",
        "-b:v",
        "6M",
        "-flags",
        "+ilme+ildct",
        "-alternate_scan",
        "1",
        "-g",
        "12",
        "-bf",
        "2",
        "-aspect",
        "16:9",
    ];
    let h264 = [
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-x264opts",
        "tff=1:interlaced=1",
        "-g",
        "50",
    ];
    let cases: [InterlacedCase<'_>; 6] = [
        ("mpeg2.ts", SOURCE, &mpeg2, &["-c:a", "ac3"], true),
        (
            "mpeg2.mpg",
            SOURCE,
            &mpeg2,
            &["-c:a", "mp2", "-b:a", "224k", "-f", "vob"],
            true,
        ),
        (
            "ac3.vob",
            SOURCE,
            &mpeg2,
            &["-c:a", "ac3", "-f", "dvd"],
            true,
        ),
        (
            "lpcm.vob",
            SOURCE,
            &mpeg2,
            &["-c:a", "pcm_dvd", "-f", "dvd"],
            true,
        ),
        ("mbaff.ts", SOURCE, &h264, &["-c:a", "aac"], true),
        (
            "progressive.ts",
            PROGRESSIVE,
            &["-c:v", "mpeg2video", "-b:v", "6M", "-g", "12", "-bf", "2"],
            &["-c:a", "ac3"],
            false,
        ),
    ];
    let mut paths = Vec::new();
    for (name, source, video, audio, interlaced) in cases {
        let path = folder.join(name);
        let mut args = vec![
            "-filter_complex",
            source,
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-map",
            "[v]",
            "-map",
            "0:a",
            "-t",
            "10",
        ];
        args.extend(video);
        args.extend(audio);
        ffmpeg(&args, &path)?;
        paths.push((path, interlaced));
    }
    Ok(paths)
}

/// Each interlaced fixture remuxes to fragments that decode alone, with
/// MPEG-2 under `mp4v` and a `fiel` box when interlaced, and LPCM decoded
/// as FFmpeg decodes it.
#[test]
#[ignore = "generates MPEG-2 and interlaced H.264 TS, MPEG-2 program streams and VOBs with FFmpeg 9, decodes with ffprobe and libavcodec 63 (set FLICK_MPV_LIBRARY beside it)"]
fn real_mpeg2_and_interlaced_files_remux_to_fragments_that_decode_alone() -> Result<()> {
    let folder = tempfile::tempdir()?;
    for (path, interlaced) in interlaced_fixtures(folder.path())? {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("lpcm") {
            // DVD LPCM stays on libmpv (see ps.rs).
            ensure!(
                Local::open(&path).is_err(),
                "{name}: LPCM should stay on libmpv"
            );
            continue;
        }
        let mut local = Local::open(&path).with_context(|| name.to_string())?;
        ensure!(
            local.interlaced() == interlaced,
            "{name}: interlaced should be {interlaced}"
        );
        let init = local.init(Part::Main)?;
        let mpeg2 = !name.starts_with("mbaff");
        ensure!(
            init.windows(4).any(|w| w == b"mp4v") == mpeg2,
            "{name}: sample entry"
        );
        ensure!(
            init.windows(6).any(|w| w == b"fiel\x02\x01") == interlaced,
            "{name}: fiel box"
        );
        drop(local);
        check_fragments(&path, folder.path())?;
    }
    Ok(())
}

/// Each fixture's video, as AVPlayer gets it, decodes with libavcodec to
/// whole 720×576 frames flagged as fields when interlaced, in
/// presentation order a frame apart, before and after a flush: what
/// Flick's own decoder (`av_software_video`) shows.
#[test]
#[ignore = "generates MPEG-2 and interlaced H.264 with FFmpeg 9 and decodes them with libavcodec 63 (set FLICK_MPV_LIBRARY beside it)"]
fn real_interlaced_video_decodes_with_libavcodec() -> Result<()> {
    let folder = tempfile::tempdir()?;
    for (path, interlaced) in interlaced_fixtures(folder.path())? {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("lpcm") {
            continue;
        }
        let mut local = Local::open(&path).with_context(|| name.to_string())?;
        let (decoder_name, extradata) = local.video_decoder().context("No decoder")?;
        let mut decoder = crate::ffmpeg_rt::Decoder::video(decoder_name, &extradata)?;
        let segments = local.cuts().len();
        ensure!(segments >= 2, "{name}: {segments} segments");
        let decode = |decoder: &mut crate::ffmpeg_rt::Decoder,
                      frames: Vec<(i64, Vec<u8>)>,
                      times: &mut Vec<i64>|
         -> Result<()> {
            let mut receive = |decoder: &mut crate::ffmpeg_rt::Decoder| -> Result<()> {
                while let Some(picture) = decoder.receive_picture()? {
                    ensure!(
                        (picture.width, picture.height) == (720, 576),
                        "{name}: {}×{}",
                        picture.width,
                        picture.height
                    );
                    ensure!(
                        picture.interlaced == interlaced,
                        "{name}: interlaced {}",
                        picture.interlaced
                    );
                    times.push(picture.pts.context("No time")?);
                }
                Ok(())
            };
            for (pts, data) in frames {
                decoder.send(Some(&data), Some(pts))?;
                receive(decoder)?;
            }
            decoder.send(None, None)?;
            receive(decoder)
        };
        let mut times = Vec::new();
        for number in 0..segments {
            let frames = local.video_frames(number)?;
            decoder.flush();
            decode(&mut decoder, frames, &mut times)?;
        }
        // 10 s at 25 frames a second; an open GOP's leading pictures are
        // left out at each cut, as in the fragments.
        ensure!(
            (240..=250).contains(&times.len()),
            "{name}: {} pictures",
            times.len()
        );
        ensure!(
            times
                .windows(2)
                .all(|pair| (40_000_000..=120_000_000).contains(&(pair[1] - pair[0]))),
            "{name}: times out of order or apart: {times:?}"
        );
        // A seek: the second segment again, after a flush, gives the same
        // pictures.
        let mut again = Vec::new();
        decoder.flush();
        decode(&mut decoder, local.video_frames(1)?, &mut again)?;
        ensure!(!again.is_empty(), "{name}: no pictures after a flush");
        let cut = local.cuts()[1];
        let expected: Vec<i64> = times
            .iter()
            .copied()
            .filter(|&time| time >= cut && again.last().is_some_and(|&last| time <= last))
            .collect();
        ensure!(again == expected, "{name}: {again:?} against {expected:?}");
    }
    Ok(())
}

/// AVPlayer plays, seeks and resumes each interlaced fixture.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "drives macOS AVPlayer in real time on generated MPEG-2 and interlaced H.264 files with libavcodec 63"]
fn real_mpeg2_and_interlaced_avplayer_plays_seeks_and_resumes() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let tester = super::tests::compile_avplayer_tester(folder.path())?;
    for (path, _) in interlaced_fixtures(folder.path())? {
        // DVD LPCM stays on libmpv (see ps.rs).
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("lpcm"))
        {
            continue;
        }
        check_avplayer(&tester, &path)?;
    }
    Ok(())
}
