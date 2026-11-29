//! Command-line options, as VLC's, and handing files to a Flick that is
//! already running.
//!
//! `flick [OPTIONS] [MEDIA...]` opens the first file, link, or stream and
//! queues the rest. A second `flick` sends its media to the running one
//! over a Unix socket in Flick's data folder and exits, unless it is given
//! `--new-instance`. (Opening files from Finder already reaches the
//! running app through macOS.)

use anyhow::{Context, Result, bail};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// What the command line asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Launch {
    /// Files, folders, playlists, links, and stream addresses, in order.
    pub media: Vec<String>,
    pub fullscreen: bool,
    /// Seconds to start the first video at, instead of where it was left.
    pub start: Option<f64>,
    /// Percent, 0 to 200.
    pub volume: Option<f64>,
    pub speed: Option<f64>,
    pub mute: bool,
    pub sub_file: Option<PathBuf>,
    pub audio_file: Option<PathBuf>,
    pub repeat: bool,
    pub pip: bool,
    /// Quit once the queue has played, as VLC's `--play-and-exit`.
    pub play_and_exit: bool,
    pub new_instance: bool,
}

static LAUNCH: OnceLock<Launch> = OnceLock::new();

/// The options this launch was given.
pub fn launch() -> &'static Launch {
    LAUNCH.get_or_init(Launch::default)
}

pub fn set_launch(launch: Launch) {
    let _ = LAUNCH.set(launch);
}

/// Seconds from `12.5`, `1:30`, or `1:02:03`.
fn seconds(text: &str) -> Option<f64> {
    crate::model::parse_time(text).or_else(|| text.parse::<f64>().ok().filter(|s| *s >= 0.))
}

pub const USAGE: &str = "Usage: flick [OPTIONS] [MEDIA...]

Media are files, folders, playlists, web links, and stream addresses
(rtsp://, udp://, and others). The first plays and the rest are queued.

Options:
  -f, --fullscreen       Start in fullscreen
      --start TIME       Start at TIME (seconds, 1:30, or 1:02:03)
      --volume PERCENT   Volume from 0 to 200
      --speed RATE       Playback speed, such as 1.5
      --mute             Start muted
      --sub-file FILE    Load a subtitle file
      --audio-file FILE  Load an audio track
      --repeat           Repeat the video
      --pip              Play in picture in picture
      --play-and-exit    Quit when the queue has played
      --new-instance     Open another Flick instead of using the running one
  -h, --help             Show this help
  -V, --version          Show the version
      --smoke-test VIDEO
      --benchmark VIDEO [--seconds N] [--size WxH] [--interval-ms N]";

/// Parses the arguments after the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Launch> {
    let mut launch = Launch::default();
    let mut args = args.into_iter();
    let value = |args: &mut dyn Iterator<Item = OsString>, name: &str| -> Result<String> {
        args.next()
            .and_then(|value| value.into_string().ok())
            .with_context(|| format!("{name} needs a value"))
    };
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            launch.media.push(arg.to_string_lossy().into_owned());
            continue;
        };
        match text {
            "-f" | "--fullscreen" => launch.fullscreen = true,
            "--mute" => launch.mute = true,
            "--repeat" | "--loop" => launch.repeat = true,
            "--pip" => launch.pip = true,
            "--play-and-exit" => launch.play_and_exit = true,
            "--new-instance" => launch.new_instance = true,
            "--start" => {
                let text = value(&mut args, "--start")?;
                launch.start =
                    Some(seconds(&text).with_context(|| format!("{text} is not a time"))?);
            }
            "--volume" => {
                let text = value(&mut args, "--volume")?;
                let volume: f64 = text
                    .parse()
                    .with_context(|| format!("{text} is not a volume"))?;
                launch.volume = Some(volume.clamp(0., 200.));
            }
            "--speed" => {
                let text = value(&mut args, "--speed")?;
                let speed: f64 = text
                    .parse()
                    .with_context(|| format!("{text} is not a speed"))?;
                launch.speed = Some(speed.clamp(crate::store::MIN_SPEED, crate::store::MAX_SPEED));
            }
            "--sub-file" => launch.sub_file = Some(PathBuf::from(value(&mut args, "--sub-file")?)),
            "--audio-file" => {
                launch.audio_file = Some(PathBuf::from(value(&mut args, "--audio-file")?))
            }
            other if other.starts_with("--") && other.contains('=') => {
                // --name=value, as many programs accept.
                let (name, value) = other.split_once('=').unwrap_or_default();
                let parsed = parse([OsString::from(name), OsString::from(value)])?;
                launch.merge(parsed);
            }
            other if other.starts_with('-') && other.len() > 1 && !Path::new(other).exists() => {
                bail!("Unknown option {other}. Run flick --help for the options.")
            }
            media => launch.media.push(media.to_owned()),
        }
    }
    Ok(launch)
}

impl Launch {
    fn merge(&mut self, other: Launch) {
        self.media.extend(other.media);
        self.fullscreen |= other.fullscreen;
        self.mute |= other.mute;
        self.repeat |= other.repeat;
        self.pip |= other.pip;
        self.play_and_exit |= other.play_and_exit;
        self.new_instance |= other.new_instance;
        self.start = other.start.or(self.start);
        self.volume = other.volume.or(self.volume);
        self.speed = other.speed.or(self.speed);
        self.sub_file = other.sub_file.or(self.sub_file.take());
        self.audio_file = other.audio_file.or(self.audio_file.take());
    }

    /// Media as the running Flick or this one opens it: local paths made
    /// absolute, links and addresses as they are.
    pub fn media_paths(&self) -> Vec<PathBuf> {
        let here = std::env::current_dir().unwrap_or_default();
        self.media
            .iter()
            .map(|media| {
                if media.contains("://") || media.starts_with("magnet:") {
                    PathBuf::from(media)
                } else {
                    here.join(media)
                }
            })
            .collect()
    }
}

#[cfg(unix)]
fn socket_path() -> PathBuf {
    crate::remote_client::default_data_dir().join("instance.sock")
}

/// Sends `media` to a Flick that is already running. True when one took
/// them, so this launch can end.
pub fn hand_to_running(media: &[PathBuf]) -> bool {
    #[cfg(unix)]
    {
        use std::io::Write;
        let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket_path()) else {
            return false;
        };
        let lines: String = media
            .iter()
            .map(|path| format!("{}\n", path.to_string_lossy()))
            .collect();
        stream.write_all(lines.as_bytes()).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = media;
        false
    }
}

/// Listens for later launches' media and opens them here, through the
/// same queue as files opened from Finder.
pub fn listen_for_launches() {
    #[cfg(unix)]
    {
        use std::io::{BufRead, BufReader};
        let path = socket_path();
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        // A socket left by a Flick that crashed answers nobody.
        let _ = std::fs::remove_file(&path);
        let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
            tracing::warn!(path = %path.display(), "Could not listen for other launches");
            return;
        };
        let _ = std::thread::Builder::new()
            .name("flick-instance".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let paths: Vec<PathBuf> = BufReader::new(stream)
                        .lines()
                        .map_while(Result::ok)
                        .filter(|line| !line.is_empty())
                        .map(PathBuf::from)
                        .collect();
                    tracing::info!(count = paths.len(), "Opening media from another launch");
                    crate::ui::queue_open_paths(paths);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &[&str]) -> Vec<OsString> {
        text.iter().map(OsString::from).collect()
    }

    #[test]
    fn vlc_style_options_parse() {
        let launch = parse(args(&[
            "-f",
            "--start",
            "1:30",
            "--volume=150",
            "--speed",
            "2",
            "--sub-file",
            "a.srt",
            "--play-and-exit",
            "movie.mkv",
            "rtsp://cam/live",
        ]))
        .unwrap();
        assert!(launch.fullscreen && launch.play_and_exit);
        assert_eq!(launch.start, Some(90.));
        assert_eq!(launch.volume, Some(150.));
        assert_eq!(launch.speed, Some(2.));
        assert_eq!(launch.sub_file.as_deref(), Some(Path::new("a.srt")));
        assert_eq!(launch.media, ["movie.mkv", "rtsp://cam/live"]);
        let paths = launch.media_paths();
        assert!(paths[0].is_absolute());
        assert_eq!(paths[1], PathBuf::from("rtsp://cam/live"));
        assert_eq!(parse(args(&["--start", "12.5"])).unwrap().start, Some(12.5));
        assert_eq!(
            parse(args(&["--volume", "900"])).unwrap().volume,
            Some(200.)
        );
        assert!(parse(args(&["--bogus"])).is_err());
        assert!(parse(args(&["--start"])).is_err());
        assert!(parse(args(&["--start", "soon"])).is_err());
    }
}
