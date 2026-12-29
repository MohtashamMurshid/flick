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
      --probe-disc-libraries  Report whether DVD and Blu-ray menus can load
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

fn starts_with_ignore_ascii_case(text: &str, prefix: &[u8]) -> bool {
    text.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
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
                if media.contains("://")
                    || starts_with_ignore_ascii_case(media, b"flick:")
                    || starts_with_ignore_ascii_case(media, b"magnet:")
                {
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

/// Windows has no Unix sockets in std: the running Flick listens on a
/// loopback port, written here with a secret that later launches send
/// first, so other programs can't make it open things.
#[cfg(not(unix))]
fn port_path() -> PathBuf {
    crate::remote_client::default_data_dir().join("instance.port")
}

/// Sends `media` to a Flick that is already running. True when one took
/// them, so this launch can end.
pub fn hand_to_running(media: &[PathBuf]) -> bool {
    use std::io::Write;
    let lines: String = media
        .iter()
        .map(|path| format!("{}\n", path.to_string_lossy()))
        .collect();
    #[cfg(unix)]
    {
        let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket_path()) else {
            return false;
        };
        stream.write_all(lines.as_bytes()).is_ok()
    }
    #[cfg(not(unix))]
    {
        let Ok(saved) = std::fs::read_to_string(port_path()) else {
            return false;
        };
        let Some((port, secret)) = saved.trim().split_once(' ') else {
            return false;
        };
        let Ok(port) = port.parse::<u16>() else {
            return false;
        };
        let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let Ok(mut stream) =
            std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(500))
        else {
            return false;
        };
        stream
            .write_all(format!("{secret}\n{lines}").as_bytes())
            .is_ok()
    }
}

/// The media lines another launch sent, once it has proved itself with
/// `secret` when one is set.
fn read_launch(stream: impl std::io::Read, secret: Option<&str>) -> Vec<PathBuf> {
    use std::io::{BufRead, BufReader};
    let mut lines = BufReader::new(stream).lines().map_while(Result::ok);
    if let Some(secret) = secret
        && lines.next().as_deref() != Some(secret)
    {
        return Vec::new();
    }
    lines
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn open_launch(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    tracing::info!(count = paths.len(), "Opening media from another launch");
    crate::ui::queue_open_paths(paths);
}

/// Listens for later launches' media and opens them here, through the
/// same queue as files opened from Finder.
pub fn listen_for_launches() {
    #[cfg(unix)]
    {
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
                    open_launch(read_launch(stream, None));
                }
            });
    }
    #[cfg(not(unix))]
    {
        let path = port_path();
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 0)) else {
            tracing::warn!("Could not listen for other launches");
            return;
        };
        let secret = crate::web_remote::new_password();
        let Ok(address) = listener.local_addr() else {
            return;
        };
        if secret.is_empty()
            || std::fs::write(&path, format!("{} {secret}", address.port())).is_err()
        {
            tracing::warn!(path = %path.display(), "Could not listen for other launches");
            return;
        }
        let _ = std::thread::Builder::new()
            .name("flick-instance".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    open_launch(read_launch(stream, Some(secret.as_str())));
                }
            });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn launches_must_know_the_secret_when_there_is_one() {
        let sent = b"s3cret\n/a/one.mkv\n\nhttps://example.com/two\n";
        assert_eq!(
            read_launch(&sent[..], Some("s3cret")),
            [
                PathBuf::from("/a/one.mkv"),
                PathBuf::from("https://example.com/two")
            ]
        );
        assert!(read_launch(&sent[..], Some("other")).is_empty());
        assert_eq!(
            read_launch(&b"/a/one.mkv\n"[..], None),
            [PathBuf::from("/a/one.mkv")]
        );
    }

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

    #[test]
    fn media_paths_preserves_flick_and_magnet_links_verbatim() {
        let launch = parse(args(&[
            "flick://open?url=https%3A%2F%2Fexample.com%2Fa.mp4",
            "FLICK://OPEN?url=https://example.com/b.mp4",
            "flick:open?url=https://example.com/c.mp4",
            "magnet:?xt=urn:btih:abc",
            "MAGNET:?xt=urn:btih:def",
            "relative/clip.mkv",
            "é.mkv",
        ]))
        .unwrap();
        let cwd = std::env::current_dir().unwrap_or_default();
        let paths = launch.media_paths();
        assert_eq!(
            paths[0],
            PathBuf::from("flick://open?url=https%3A%2F%2Fexample.com%2Fa.mp4")
        );
        assert_eq!(
            paths[1],
            PathBuf::from("FLICK://OPEN?url=https://example.com/b.mp4")
        );
        assert_eq!(
            paths[2],
            PathBuf::from("flick:open?url=https://example.com/c.mp4")
        );
        assert_eq!(paths[3], PathBuf::from("magnet:?xt=urn:btih:abc"));
        assert_eq!(paths[4], PathBuf::from("MAGNET:?xt=urn:btih:def"));
        assert_eq!(paths[5], cwd.join("relative/clip.mkv"));
        assert_eq!(paths[6], cwd.join("é.mkv"));
    }
}
