//! Opening discs and capture devices, as VLC's Open Disc and Open Capture
//! Device do.
//!
//! - **Blu-ray**: a `BDMV` folder, a disc's mount, or an ISO image plays
//!   its main title through libbluray (`bd://`, with `bluray-device`).
//!   Discs with AACS or BD+ encryption need keys libbluray finds itself.
//! - **DVD**: libmpv here has no DVD navigation, so a `VIDEO_TS` folder
//!   plays its main title: the largest title set's VOB files joined with
//!   FFmpeg's `concat` protocol. There are no DVD menus.
//! - **Audio CD**: macOS mounts one as a folder of AIFF files, which plays
//!   like any folder.
//! - **Capture devices**: cameras, microphones, and screens through
//!   FFmpeg's AVFoundation input (`av://avfoundation:<device>`), named as
//!   macOS names them.

use super::*;
use crate::i18n::{tr, trf};
use std::path::Path;

/// What kind of disc a folder or image is.
#[derive(Clone, Debug, PartialEq)]
pub enum Disc {
    /// A Blu-ray folder or image, played by libbluray.
    Bluray(PathBuf),
    /// A DVD's main title set, as its VOB files in order.
    Dvd(Vec<PathBuf>),
    /// A folder of audio tracks, such as a mounted audio CD.
    Audio(PathBuf),
}

/// Recognizes a disc at `path`: a mount or folder holding `BDMV` or
/// `VIDEO_TS`, one of those folders itself, an ISO image, or a folder of
/// audio tracks.
pub fn disc(path: &Path) -> Option<Disc> {
    let named = |name: &str| {
        path.file_name()
            .is_some_and(|file| file.eq_ignore_ascii_case(name))
    };
    if path.is_file() {
        let iso = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("iso"));
        return iso.then(|| Disc::Bluray(path.to_path_buf()));
    }
    let child = |name: &str| {
        std::fs::read_dir(path).ok()?.flatten().find_map(|entry| {
            entry
                .file_name()
                .eq_ignore_ascii_case(name)
                .then(|| entry.path())
        })
    };
    if named("BDMV") {
        return path.parent().map(|disc| Disc::Bluray(disc.to_path_buf()));
    }
    if child("BDMV").is_some() {
        return Some(Disc::Bluray(path.to_path_buf()));
    }
    let video_ts = if named("VIDEO_TS") {
        Some(path.to_path_buf())
    } else {
        child("VIDEO_TS")
    };
    if let Some(folder) = video_ts {
        let title = main_title(&folder);
        return (!title.is_empty()).then_some(Disc::Dvd(title));
    }
    let audio = std::fs::read_dir(path).ok()?.flatten().any(|entry| {
        entry.path().extension().is_some_and(|extension| {
            ["aiff", "aif", "wav", "flac", "m4a", "mp3"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    });
    audio.then(|| Disc::Audio(path.to_path_buf()))
}

/// The largest title set's content VOBs, `VTS_nn_1.VOB` onward, in order.
/// `VTS_nn_0.VOB` is the title set's menu and is left out.
fn main_title(video_ts: &Path) -> Vec<PathBuf> {
    let mut sets: std::collections::BTreeMap<String, (u64, Vec<(u32, PathBuf)>)> =
        Default::default();
    for entry in std::fs::read_dir(video_ts).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_uppercase();
        let Some(rest) = name
            .strip_prefix("VTS_")
            .and_then(|rest| rest.strip_suffix(".VOB"))
        else {
            continue;
        };
        let Some((set, part)) = rest.split_once('_') else {
            continue;
        };
        if part == "0" || part.parse::<u32>().is_err() {
            continue;
        }
        let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        let number = part.parse::<u32>().unwrap_or_default();
        let title = sets.entry(set.to_owned()).or_default();
        title.0 += size;
        title.1.push((number, entry.path()));
    }
    let mut largest = sets
        .into_values()
        .max_by_key(|(size, _)| *size)
        .map(|(_, parts)| parts)
        .unwrap_or_default();
    largest.sort();
    largest.into_iter().map(|(_, path)| path).collect()
}

/// Archive extensions libmpv opens through libarchive.
pub const ARCHIVES: &[&str] = &["zip", "rar", "7z", "tar", "tgz", "cbz", "cbr"];

pub fn is_archive(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        ARCHIVES
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// The videos and songs inside an archive, in natural order, as libmpv's
/// `archive://` addresses. Listed with the system's libarchive tool
/// (`bsdtar` on macOS, `tar` elsewhere), as libmpv reads them with
/// libarchive too.
pub fn archive_entries(archive: &Path) -> anyhow::Result<Vec<String>> {
    use anyhow::Context as _;
    let tool = if cfg!(target_os = "macos") {
        "bsdtar"
    } else {
        "tar"
    };
    let output = std::process::Command::new(tool)
        .arg("-tf")
        .arg(archive)
        .output()
        .with_context(|| trf("Run {0} to list the archive", &[&tool]))?;
    anyhow::ensure!(
        output.status.success(),
        trf(
            "Could not read the archive: {0}",
            &[&(String::from_utf8_lossy(&output.stderr).trim())]
        )
    );
    let base = archive.to_string_lossy();
    let mut entries: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|entry| !entry.ends_with('/'))
        .filter(|entry| {
            let path = Path::new(entry);
            flick_core::library::is_video(path) || flick_tags::is_audio(path)
        })
        .map(str::to_owned)
        .collect();
    entries.sort_by(|a, b| crate::queue::natural_order(Path::new(a), Path::new(b)));
    Ok(entries
        .into_iter()
        .map(|entry| format!("archive://{base}|/{}", entry.trim_start_matches('/')))
        .collect())
}

/// FFmpeg's concat protocol over `parts`, as libmpv opens it.
pub fn concat_url(parts: &[PathBuf]) -> String {
    let joined = parts
        .iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("|");
    format!("lavf://concat:{joined}")
}

/// [`capture_devices`], looked up at most every ten seconds, since the
/// command center lists them each time it draws.
pub fn capture_devices_cached() -> Vec<String> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match &*cache {
        Some((at, devices)) if at.elapsed() < Duration::from_secs(10) => devices.clone(),
        _ => {
            let devices = capture_devices();
            *cache = Some((Instant::now(), devices.clone()));
            devices
        }
    }
}

/// The name sent to FFmpeg differs from the screen label in the interface.
pub fn capture_device_label(device: &str) -> std::borrow::Cow<'_, str> {
    if let Some(index) = device.strip_prefix("Capture screen ") {
        trf("Capture screen {0}", &[&index]).into()
    } else {
        device.into()
    }
}

/// Cameras and screens to capture from, as FFmpeg's AVFoundation input
/// names them; empty where there is no such input.
pub fn capture_devices() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        macos::devices()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::CStr;

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    /// Video capture devices by name, then each screen as FFmpeg numbers
    /// them: `Capture screen 0` onward.
    pub fn devices() -> Vec<String> {
        autoreleasepool(|_| {
            let mut names = Vec::new();
            // SAFETY: standard AVFoundation and AppKit class methods; the
            // arrays and strings are autoreleased and read inside the pool.
            unsafe {
                let video: *mut AnyObject =
                    msg_send![class!(NSString), stringWithUTF8String: c"vide".as_ptr()];
                let devices: *mut AnyObject =
                    msg_send![class!(AVCaptureDevice), devicesWithMediaType: video];
                if !devices.is_null() {
                    let count: usize = msg_send![devices, count];
                    for index in 0..count {
                        let device: *mut AnyObject = msg_send![devices, objectAtIndex: index];
                        let name: *mut AnyObject = msg_send![device, localizedName];
                        if name.is_null() {
                            continue;
                        }
                        let text: *const std::ffi::c_char = msg_send![name, UTF8String];
                        if !text.is_null() {
                            names.push(CStr::from_ptr(text).to_string_lossy().into_owned());
                        }
                    }
                }
                let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
                let count: usize = if screens.is_null() {
                    0
                } else {
                    msg_send![screens, count]
                };
                for index in 0..count {
                    names.push(format!("Capture screen {index}"));
                }
            }
            names
        })
    }
}

impl Flick {
    /// Asks for a disc, its folder, or an image, then plays it.
    pub(super) fn choose_disc(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(tr("Open Disc").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.open_disc(path, window, cx));
            }
        })
        .detach();
    }

    pub(super) fn open_disc(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        match disc(&path) {
            Some(Disc::Bluray(device)) => {
                let Some(device) = device.to_str() else {
                    return;
                };
                if let Some(player) = &self.player
                    && let Err(error) = player.set_optional_property("bluray-device", device)
                {
                    self.error = Some(trf(
                        "This libmpv can't play Blu-ray discs. {0}",
                        &[&format_args!("{:#}", error)],
                    ));
                    cx.notify();
                    return;
                }
                self.open_titled_stream(
                    "bd://".into(),
                    format!("{name} (Blu-ray)"),
                    player_ui::Origin::Pointer,
                    window,
                    cx,
                );
            }
            Some(Disc::Dvd(parts)) => {
                self.open_titled_stream(
                    concat_url(&parts),
                    format!("{name} (DVD)"),
                    player_ui::Origin::Pointer,
                    window,
                    cx,
                );
            }
            Some(Disc::Audio(folder)) => {
                self.import_paths(vec![folder], window, cx);
            }
            None => {
                self.error = Some(trf(
                    "{0} is not a Blu-ray, DVD, or audio CD, nor a disc image.",
                    &[&name],
                ));
                cx.notify();
            }
        }
    }

    /// Plays the first video or song in an archive and queues the rest, as
    /// VLC opens files inside archives.
    pub(super) fn open_archive(
        &mut self,
        archive: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let entries = cx
                .background_executor()
                .spawn(async move { archive_entries(&archive) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match entries {
                Ok(entries) if !entries.is_empty() => {
                    let first = entries[0].clone();
                    let title = crate::streams::title(&first);
                    if this.open_titled_stream(first, title, player_ui::Origin::Pointer, window, cx)
                    {
                        for entry in &entries[1..] {
                            this.queue.add(Path::new(entry));
                        }
                    }
                }
                Ok(_) => {
                    this.error = Some(tr("There are no videos or songs in this archive.").into());
                    cx.notify();
                }
                Err(error) => {
                    this.error = Some(format!("{error:#}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Plays what a capture device sees, by its AVFoundation name.
    pub(super) fn open_capture(
        &mut self,
        device: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_titled_stream(
            format!("av://avfoundation:{device}"),
            capture_device_label(&device).into_owned(),
            player_ui::Origin::Pointer,
            window,
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn dvd_folders_play_their_largest_title_set_in_order() {
        let root = tempfile::tempdir().unwrap();
        let ts = root.path().join("MOVIE/VIDEO_TS");
        touch(&ts.join("VIDEO_TS.IFO"), 10);
        touch(&ts.join("VTS_01_0.VOB"), 5000);
        touch(&ts.join("VTS_01_1.VOB"), 100);
        touch(&ts.join("VTS_02_0.VOB"), 10);
        touch(&ts.join("VTS_02_2.VOB"), 900);
        touch(&ts.join("VTS_02_1.VOB"), 900);
        touch(&ts.join("vts_02_10.vob"), 1);
        let expected = Disc::Dvd(vec![
            ts.join("VTS_02_1.VOB"),
            ts.join("VTS_02_2.VOB"),
            ts.join("vts_02_10.vob"),
        ]);
        assert_eq!(disc(&root.path().join("MOVIE")), Some(expected.clone()));
        assert_eq!(disc(&ts), Some(expected));
        let Some(Disc::Dvd(parts)) = disc(&ts) else {
            unreachable!()
        };
        assert!(concat_url(&parts).starts_with("lavf://concat:"));
        assert_eq!(concat_url(&parts).matches('|').count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn archives_list_their_media_in_natural_order() {
        let root = tempfile::tempdir().unwrap();
        for name in ["Episode 10.mkv", "Episode 2.mkv", "notes.txt", "Song.flac"] {
            touch(&root.path().join("in").join(name), 4);
        }
        let archive = root.path().join("clips.tar");
        let tool = if cfg!(target_os = "macos") {
            "bsdtar"
        } else {
            "tar"
        };
        let made = std::process::Command::new(tool)
            .arg("-cf")
            .arg(&archive)
            .arg("-C")
            .arg(root.path().join("in"))
            .arg(".")
            .status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let entries = archive_entries(&archive).unwrap();
        let names: Vec<_> = entries
            .iter()
            .map(|url| crate::streams::title(url))
            .collect();
        assert_eq!(names, ["Episode 2.mkv", "Episode 10.mkv", "Song.flac"]);
        assert!(entries[0].starts_with("archive://"));
        assert!(is_archive(&archive) && !is_archive(Path::new("a.mkv")));
    }

    #[test]
    fn blu_ray_folders_images_and_audio_cds_are_recognized() {
        let root = tempfile::tempdir().unwrap();
        let movie = root.path().join("MOVIE");
        touch(&movie.join("BDMV/index.bdmv"), 10);
        assert_eq!(disc(&movie), Some(Disc::Bluray(movie.clone())));
        assert_eq!(disc(&movie.join("BDMV")), Some(Disc::Bluray(movie.clone())));
        let iso = root.path().join("Movie.ISO");
        touch(&iso, 10);
        assert_eq!(disc(&iso), Some(Disc::Bluray(iso.clone())));
        let cd = root.path().join("Audio CD");
        touch(&cd.join("1 Audio Track.aiff"), 10);
        assert_eq!(disc(&cd), Some(Disc::Audio(cd.clone())));
        let other = root.path().join("Other");
        touch(&other.join("notes.txt"), 10);
        assert_eq!(disc(&other), None);
        assert_eq!(disc(&root.path().join("notes.txt")), None);
    }
}
