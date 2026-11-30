//! Real files in the packet containers, generated with FFmpeg: each
//! segment must decode on its own, and AVPlayer must play, seek and resume.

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

/// Every fragment, last first, decodes after the init segment alone.
fn check_fragments(path: &Path, folder: &Path) -> Result<()> {
    let mut local = Local::open(path).with_context(|| path.display().to_string())?;
    ensure!(local.duration() > 1., "{}: no duration", path.display());
    let init = local.init();
    let count = local.segments();
    ensure!(count >= 2, "{}: one segment", path.display());
    for number in (0..count).rev() {
        let fragment = local.fragment(number)?;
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
            }
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join("\n"));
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
        let init = local.init();
        let (mut video_times, mut audio_times) = (Vec::<f64>::new(), Vec::<f64>::new());
        for number in 0..local.segments() {
            let out = folder.path().join(format!("{name}-{number}.mp4"));
            std::fs::write(&out, [init.as_slice(), &local.fragment(number)?].concat())?;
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
