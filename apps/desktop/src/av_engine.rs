//! Playback through AVFoundation on macOS, directly or through loopback HLS.
//!
//! libmpv draws each frame through OpenGL, which Apple runs on Metal: for
//! 4K60 H.264 that cost Flick 14.6% of a core, VLC 7.2%, and AVPlayer 2.5%,
//! with WindowServer at 26%, 23%, and 7% to composite them. So a local
//! video AVFoundation decodes in hardware plays through AVPlayer on an
//! AVPlayerLayer inside Flick's video layer. The MKV remuxer provides the
//! video and default audio as HLS, and Flick overlays the subtitles it can
//! draw: text, Blu-ray and DVD bitmaps, and styled ASS through libass. For
//! files, an audio tap applies volume above 100%, the equalizer, and stereo
//! modes ([`crate::audio_tap`]). Unsupported effects and other subtitles
//! hand playback back to libmpv at the same moment. See
//! [`Native::take_fallback`].
//!
//! The engine lives in the player proxy and is driven from the main thread,
//! where Flick's interface reads and controls it. libmpv stays loaded and
//! idle beside it, receiving shared properties so a hand-back finds it set up.

// Elsewhere there is no engine; the parsing stays for one day having one.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::playback::{PlaybackSnapshot, PlayerEvent, VideoLayer};
use crate::player_prefs::{AudioEffects, PlayerPreferences};
use crate::video_adjust::LayerFilter;
use crate::video_geometry::{Geometry, VideoSize};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where playback must go back to libmpv, and what to do there.
#[derive(Debug, Default, PartialEq)]
pub struct Fallback {
    pub position: f64,
    pub paused: bool,
    /// Commands AVPlayer couldn't run, for libmpv once the file loads.
    pub replay: Vec<Vec<String>>,
}

/// What choosing an audio track in a remuxed file does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioSwitch {
    /// Nothing: it plays already, or libmpv's "auto".
    Stay,
    /// AVPlayer switches to rendition `n`, in the order AVPlayer lists them.
    Rendition(usize),
    /// libmpv plays it: one AVPlayer doesn't get, or no sound at all.
    Handover,
}

/// What `aid` = `value` does, with `selected` the libmpv ID of the
/// track playing and `renditions` the IDs of those served as HLS
/// alternate renditions, in order.
fn audio_switch(value: &str, selected: Option<i64>, renditions: &[i64]) -> AudioSwitch {
    let value = value.trim();
    if value == "auto" {
        return AudioSwitch::Stay;
    }
    let Ok(id) = value.parse::<i64>() else {
        return AudioSwitch::Handover;
    };
    if selected == Some(id) {
        return AudioSwitch::Stay;
    }
    renditions
        .iter()
        .position(|&rendition| rendition == id)
        .map_or(AudioSwitch::Handover, AudioSwitch::Rendition)
}

/// Marks track `id` of `kind` as the selected one, as libmpv's track list
/// does.
fn select_track(tracks: &mut [crate::playback::Track], kind: &str, id: i64) {
    for track in tracks.iter_mut().filter(|track| track.kind == kind) {
        track.selected = track.id == id;
    }
}

/// What a property means for AVPlayer.
#[derive(Debug, PartialEq)]
enum Meaning {
    /// Not about this file's picture or sound, or AVPlayer's default.
    Neutral,
    Pause(bool),
    Volume(f64),
    VolumeLimit(f64),
    Mute(bool),
    Speed(f64),
    PitchCorrection(bool),
    Loop(bool),
    AudioDevice(Option<String>),
    /// libmpv's `deinterlace`: automatic (true) or off.
    Deinterlace(bool),
    /// Something only libmpv does.
    NeedsLibmpv,
}

fn number(value: &str) -> Option<f64> {
    value.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// How AVPlayer takes `name` = `value`, as libmpv would.
fn meaning(name: &str, value: &str) -> Meaning {
    let value = value.trim();
    let off = |neutral: &[&str]| {
        if value.is_empty() || neutral.contains(&value) {
            Meaning::Neutral
        } else {
            Meaning::NeedsLibmpv
        }
    };
    let zero = || match number(value) {
        Some(0.) => Meaning::Neutral,
        None if value.is_empty() || value == "no" => Meaning::Neutral,
        _ => Meaning::NeedsLibmpv,
    };
    match name {
        "pause" => Meaning::Pause(value == "yes"),
        "mute" => Meaning::Mute(value == "yes"),
        "volume" => match number(value) {
            Some(volume) => Meaning::Volume(volume.max(0.)),
            _ => Meaning::NeedsLibmpv,
        },
        "volume-max" => number(value)
            .filter(|limit| (100. ..=1000.).contains(limit))
            .map_or(Meaning::Neutral, Meaning::VolumeLimit),
        "speed" => match number(value) {
            Some(speed) if (0.25..=4.).contains(&speed) => Meaning::Speed(speed),
            _ => Meaning::NeedsLibmpv,
        },
        "audio-pitch-correction" => Meaning::PitchCorrection(value != "no"),
        "loop-file" => Meaning::Loop(!matches!(value, "no" | "" | "0")),
        "audio-device" => Meaning::AudioDevice(
            value
                .split_once('/')
                .map(|(_, id)| id.to_owned())
                .filter(|id| !id.is_empty() && value != "auto"),
        ),
        "vf" | "af" | "glsl-shaders" | "glsl-shader-opts" | "lavfi-complex" | "video-crop"
        | "stream-record" | "audio-spdif" => off(&[]),
        "video-zoom" | "video-pan-x" | "video-pan-y" | "panscan" | "brightness" | "contrast"
        | "saturation" | "gamma" | "hue" | "audio-delay" => zero(),
        "video-rotate" => off(&["0", "no"]),
        "video-aspect-override" => off(&["no", "-1", "0"]),
        "deinterlace" => match value {
            "auto" => Meaning::Deinterlace(true),
            "no" | "" => Meaning::Deinterlace(false),
            _ => Meaning::NeedsLibmpv,
        },
        "video-unscaled" | "deband" => off(&["no"]),
        "ab-loop-a" | "ab-loop-b" => off(&["no"]),
        "sub-fps" => zero(),
        "sub-codepage" => off(&["auto", "utf-8", "UTF-8"]),
        "audio-channels" => off(&["auto", "auto-safe"]),
        "pitch" => match number(value) {
            Some(pitch) if (pitch - 1.).abs() < 1e-6 => Meaning::Neutral,
            _ => Meaning::NeedsLibmpv,
        },
        // Native MP4/MOV playback has at most one sound track.
        "aid" => off(&["1", "auto"]),
        _ => Meaning::Neutral,
    }
}

/// Properties already represented by Flick's native layout and filters.
fn layer_property(name: &str) -> bool {
    matches!(
        name,
        "video-aspect-override"
            | "video-crop"
            | "video-unscaled"
            | "panscan"
            | "video-zoom"
            | "video-pan-x"
            | "video-pan-y"
            | "video-rotate"
            | "brightness"
            | "contrast"
            | "saturation"
            | "gamma"
            | "hue"
            | "glsl-shaders"
            | "vf"
    )
}

/// What a command means for AVPlayer: handled, ignored, or for libmpv.
#[derive(Debug, PartialEq)]
enum Action {
    Seek { target: Target, exact: bool },
    TogglePause,
    ToggleMute,
    Step(isize),
    AddSpeed(f64),
    AddChapter(i64),
    Screenshot(PathBuf),
    Stop,
    Ignore,
    NeedsLibmpv,
}

#[derive(Debug, PartialEq)]
enum Target {
    Absolute(f64),
    Relative(f64),
    Percent(f64),
}

fn action(args: &[&str]) -> Action {
    match args {
        ["seek", value, rest @ ..] => {
            let Some(value) = number(value) else {
                return Action::NeedsLibmpv;
            };
            let flags = rest.first().copied().unwrap_or("relative");
            let target = if flags.contains("absolute-percent") {
                Target::Percent(value)
            } else if flags.contains("absolute") {
                Target::Absolute(value)
            } else {
                Target::Relative(value)
            };
            Action::Seek {
                target,
                exact: !flags.contains("keyframes"),
            }
        }
        ["cycle", "pause"] => Action::TogglePause,
        ["cycle", "mute"] => Action::ToggleMute,
        ["frame-step"] => Action::Step(1),
        ["frame-back-step"] => Action::Step(-1),
        ["add", "speed", step] => number(step).map_or(Action::NeedsLibmpv, Action::AddSpeed),
        ["add", "chapter", step] => step.parse().map_or(Action::NeedsLibmpv, Action::AddChapter),
        ["screenshot-to-file", path, ..] => Action::Screenshot(PathBuf::from(path)),
        ["stop", ..] => Action::Stop,
        ["osd-overlay", _, "none", ..] | ["overlay-remove", ..] | ["ao-reload"] => Action::Ignore,
        _ => Action::NeedsLibmpv,
    }
}

/// Whether AVPlayer gets `path` remuxed to HLS rather than as a file.
pub fn uses_hls(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::mkv_hls::remuxes(path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// The engine slot in the player proxy.
pub struct Native {
    layer: Option<Arc<VideoLayer>>,
    #[cfg(target_os = "macos")]
    engine: RefCell<Option<mac::Engine>>,
    fallback: RefCell<Option<Fallback>>,
    picture: Cell<bool>,
    geometry: Cell<Geometry>,
    scale: Cell<f32>,
    /// Colors and effects Core Image applies alongside the layer geometry.
    filters: RefCell<Option<Vec<LayerFilter>>>,
    /// Automatic deinterlacing, as libmpv's `deinterlace` was last set.
    deinterlace: Cell<bool>,
}

impl Native {
    pub fn new(layer: Option<Arc<VideoLayer>>) -> Self {
        Self {
            layer,
            #[cfg(target_os = "macos")]
            engine: RefCell::new(None),
            fallback: RefCell::new(None),
            picture: Cell::new(false),
            geometry: Cell::new(Geometry::default()),
            scale: Cell::new(1.),
            filters: RefCell::new(None),
            deinterlace: Cell::new(false),
        }
    }

    /// The `AVPlayer` object while it plays the file, for more layers on
    /// it, such as the video wall's.
    pub fn player_object(&self) -> Option<usize> {
        #[cfg(target_os = "macos")]
        {
            self.engine
                .borrow()
                .as_ref()
                .map(mac::Engine::player_object)
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// Whether AVPlayer is playing the file now.
    pub fn active(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.engine.borrow().is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Whether AVPlayer can play `path` as Flick needs: see the module.
    pub fn can_play(&self, path: &Path) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.layer.is_some() && mac::can_play(path)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            false
        }
    }

    /// Plays `path` through AVPlayer from the start, with the volume, mute,
    /// speed, and repeat `from` had.
    pub fn open(
        &self,
        path: &Path,
        from: &PlaybackSnapshot,
        preferences: &PlayerPreferences,
    ) -> anyhow::Result<()> {
        self.close();
        #[cfg(target_os = "macos")]
        {
            let layer = self
                .layer
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("There is no video layer"))?;
            let effects = preferences
                .native_audio_effects()
                .ok_or_else(|| anyhow::anyhow!("Audio settings require libmpv"))?;
            let engine = mac::Engine::open(
                path,
                layer,
                from,
                effects,
                preferences.max_volume,
                self.deinterlace.get(),
            )?;
            engine.place(f64::from(self.scale.get()), self.geometry.get());
            engine.set_filters(self.filters.borrow().as_deref().unwrap_or_default());
            *self.engine.borrow_mut() = Some(engine);
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (path, from, preferences);
            anyhow::bail!("AVFoundation is macOS only")
        }
    }

    pub fn close(&self) {
        #[cfg(target_os = "macos")]
        drop(self.engine.borrow_mut().take());
        self.picture.set(false);
        self.fallback.borrow_mut().take();
    }

    /// Hands playback back to libmpv, recording where it was.
    fn need_libmpv(&self, replay: Option<Vec<String>>) {
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        let mut fallback = self.fallback.borrow_mut();
        let fallback = fallback.get_or_insert_with(|| Fallback {
            position: if snapshot.eof { 0. } else { snapshot.position },
            paused: snapshot.paused,
            replay: {
                #[cfg(target_os = "macos")]
                {
                    self.engine
                        .borrow()
                        .as_ref()
                        .map_or_else(Vec::new, |engine| {
                            let mut replay = engine.subtitles.replay();
                            replay.extend(engine.audio_replay());
                            replay
                        })
                }
                #[cfg(not(target_os = "macos"))]
                {
                    Vec::new()
                }
            },
        });
        if let Some(command) = replay {
            fallback.replay.push(command);
        }
    }

    /// Where libmpv must take over, once; the engine stops playing.
    pub fn take_fallback(&self) -> Option<Fallback> {
        let fallback = self.fallback.borrow_mut().take()?;
        #[cfg(target_os = "macos")]
        drop(self.engine.borrow_mut().take());
        self.picture.set(false);
        Some(fallback)
    }

    /// Applies Flick's picture adjustment to the native layer. A missing
    /// filter chain means that libmpv must draw the whole adjustment.
    pub fn set_picture(&self, geometry: Geometry, filters: Option<Vec<LayerFilter>>) {
        if self.geometry.replace(geometry) != geometry {
            if geometry != Geometry::default()
                && self
                    .video_geometry()
                    .is_some_and(|(video, _)| !video.supports_layout())
            {
                tracing::info!(
                    "Handing playback to libmpv for video geometry with an unsupported display transform"
                );
                self.need_libmpv(None);
            }
            self.place(self.scale.get());
        }
        if *self.filters.borrow() == filters {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(engine) = self.engine.borrow().as_ref() {
            engine.set_filters(filters.as_deref().unwrap_or_default());
        }
        *self.filters.borrow_mut() = filters;
    }

    /// Refits the native layer after the view has moved or resized.
    pub fn place(&self, scale: f32) {
        self.scale.set(scale);
        #[cfg(target_os = "macos")]
        if let Some(engine) = self.engine.borrow().as_ref() {
            engine.place(f64::from(scale), self.geometry.get());
        }
    }

    pub fn video_geometry(&self) -> Option<(VideoSize, Geometry)> {
        #[cfg(target_os = "macos")]
        if let Some(engine) = self.engine.borrow().as_ref() {
            return Some((engine.video_size(), self.geometry.get()));
        }
        None
    }

    /// Updates the built-in audio settings when the app sends libmpv its af.
    pub fn set_audio_effects(&self, effects: Option<AudioEffects>) {
        #[cfg(target_os = "macos")]
        {
            let handover = self.engine.borrow_mut().as_mut().is_some_and(|engine| {
                effects.is_none_or(|effects| !engine.set_audio_effects(effects))
            });
            if handover {
                tracing::info!(name = "af", "Handing playback to libmpv");
                self.need_libmpv(None);
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = effects;
    }

    pub fn volume_after_step(&self, step: &str) -> Option<f64> {
        #[cfg(target_os = "macos")]
        {
            let step = number(step)?;
            self.engine
                .borrow()
                .as_ref()
                .map(|engine| engine.volume_after_step(step))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = step;
            None
        }
    }

    /// Applies a property to AVPlayer. Returns true for subtitle settings
    /// owned by the active engine, since its track IDs can differ from libmpv's.
    pub fn property(&self, name: &str, value: &str, picture: bool) -> bool {
        if name == "deinterlace" {
            self.deinterlace.set(value.trim() == "auto");
        }
        if !self.active() {
            return false;
        }
        let pending = self.fallback.borrow().is_some();
        #[cfg(target_os = "macos")]
        if matches!(name, "sid" | "secondary-sid" | "sub-delay") {
            let command = {
                let mut engine = self.engine.borrow_mut();
                let subtitles = &mut engine
                    .as_mut()
                    .expect("Active AVPlayer must exist")
                    .subtitles;
                if pending {
                    Some(subtitles.libmpv_selection(name, value))
                } else if name == "sub-delay" {
                    subtitles.delay = number(value).unwrap_or_default();
                    None
                } else if subtitles.select(name, value) {
                    None
                } else {
                    Some(subtitles.libmpv_selection(name, value))
                }
            };
            if let Some(command) = command {
                tracing::info!(name, value, "Handing subtitle selection to libmpv");
                self.need_libmpv(Some(command));
            }
            return true;
        }
        if pending {
            return false;
        }
        if picture && self.filters.borrow().is_some() && layer_property(name) {
            return false;
        }
        let meaning = meaning(name, value);
        #[cfg(target_os = "macos")]
        if self.is_mkv() && name == "aid" {
            // Another track served as an HLS rendition switches in
            // AVPlayer; any other goes to libmpv.
            let switch = self
                .engine
                .borrow_mut()
                .as_mut()
                .map_or(AudioSwitch::Handover, |engine| engine.switch_audio(value));
            if switch == AudioSwitch::Handover {
                tracing::info!(name, value, "Handing track selection to libmpv");
                self.need_libmpv(Some(vec!["set".into(), name.into(), value.into()]));
            }
            return false;
        }
        #[cfg(target_os = "macos")]
        let unsupported_volume = matches!(meaning, Meaning::Volume(volume) if self.engine
            .borrow_mut()
            .as_mut()
            .is_some_and(|engine| !engine.prepare_volume(volume)));
        #[cfg(not(target_os = "macos"))]
        let unsupported_volume = false;
        if meaning == Meaning::NeedsLibmpv || unsupported_volume {
            tracing::info!(name, value, "Handing playback to libmpv");
            self.need_libmpv(None);
        } else {
            #[cfg(target_os = "macos")]
            if let Some(engine) = self.engine.borrow_mut().as_mut() {
                engine.apply(meaning);
            }
        }
        false
    }

    /// Runs a command: Some when AVPlayer took it, None for libmpv (only
    /// `stop`, or when AVPlayer isn't playing).
    pub fn command(&self, args: &[&str]) -> Option<anyhow::Result<()>> {
        if !self.active() {
            return None;
        }
        #[cfg(target_os = "macos")]
        if self.fallback.borrow().is_none() {
            let mut engine = self.engine.borrow_mut();
            if let Some(engine) = engine.as_mut() {
                match args {
                    ["sub-add", path, "select"] if engine.subtitles.load(Path::new(path)) => {
                        return Some(Ok(()));
                    }
                    ["sub-add", path, "auto", title, language]
                        if engine.subtitles.add(Path::new(path), title, language) =>
                    {
                        return Some(Ok(()));
                    }
                    ["add", "sub-delay", value] if let Some(step) = number(value) => {
                        engine.subtitles.delay += step;
                        return Some(Ok(()));
                    }
                    _ => {}
                }
            }
        }
        let action = action(args);
        #[cfg(target_os = "macos")]
        let action = if matches!(action, Action::Screenshot(_)) && self.is_mkv() {
            Action::NeedsLibmpv
        } else {
            action
        };
        if self.fallback.borrow().is_some() {
            if action == Action::NeedsLibmpv {
                self.need_libmpv(Some(args.iter().map(|arg| (*arg).to_owned()).collect()));
            }
            return Some(Ok(()));
        }
        match action {
            Action::Stop => {
                self.close();
                None
            }
            Action::Ignore => Some(Ok(())),
            Action::NeedsLibmpv => {
                tracing::info!(command = ?args, "Handing playback to libmpv");
                self.need_libmpv(Some(args.iter().map(|arg| (*arg).to_owned()).collect()));
                Some(Ok(()))
            }
            #[cfg(target_os = "macos")]
            action => Some(
                self.engine
                    .borrow_mut()
                    .as_mut()
                    .map_or(Ok(()), |engine| engine.run(action)),
            ),
            #[cfg(not(target_os = "macos"))]
            _ => Some(Ok(())),
        }
    }

    pub fn seek(&self, seconds: f64, exact: bool) -> bool {
        self.command(&[
            "seek",
            &seconds.to_string(),
            if exact {
                "absolute+exact"
            } else {
                "absolute+keyframes"
            },
        ])
        .is_some()
    }

    pub fn snapshot(&self) -> Option<PlaybackSnapshot> {
        #[cfg(target_os = "macos")]
        {
            self.engine.borrow_mut().as_mut().map(mac::Engine::snapshot)
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    /// Visible cues and the next update required by the media clock.
    pub fn subtitle_frame(
        &self,
        frame: crate::subtitles::Frame,
    ) -> (crate::subtitles::Display, Option<crate::subtitles::Wake>) {
        #[cfg(target_os = "macos")]
        {
            if self.active() && self.fallback.borrow().is_none() {
                let shown = {
                    let mut engine = self.engine.borrow_mut();
                    engine
                        .as_mut()
                        .and_then(|engine| engine.subtitle_frame(frame))
                };
                if let Some(shown) = shown {
                    return shown;
                }
                self.need_libmpv(None);
            }
        }
        let _ = frame;
        (crate::subtitles::Display::default(), None)
    }

    pub fn watch_subtitle_boundary(
        &self,
        boundary: Option<f64>,
    ) -> Option<tokio::sync::oneshot::Receiver<()>> {
        #[cfg(target_os = "macos")]
        {
            self.engine
                .borrow_mut()
                .as_mut()?
                .watch_subtitle_boundary(boundary)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = boundary;
            None
        }
    }

    pub fn poll_events(&self) -> Vec<PlayerEvent> {
        #[cfg(target_os = "macos")]
        {
            if self
                .engine
                .borrow()
                .as_ref()
                .is_some_and(mac::Engine::unsupported_audio)
            {
                tracing::info!("Handing playback to libmpv for the audio format");
                self.need_libmpv(None);
                return Vec::new();
            }
            let events = self
                .engine
                .borrow_mut()
                .as_mut()
                .map_or_else(Vec::new, mac::Engine::events);
            if self.is_mkv()
                && let Some(PlayerEvent::Failed(message)) = events.first()
            {
                tracing::warn!(%message, "Retrying remuxed playback with libmpv");
                self.need_libmpv(None);
                return Vec::new();
            }
            events
        }
        #[cfg(not(target_os = "macos"))]
        Vec::new()
    }

    #[cfg(target_os = "macos")]
    fn is_mkv(&self) -> bool {
        self.engine
            .borrow()
            .as_ref()
            .is_some_and(mac::Engine::is_mkv)
    }

    /// Whether this file's picture is on AVPlayer's layer, where it stays,
    /// paused or not, until the file closes.
    pub fn picture_shown(&self) -> bool {
        self.picture.get()
    }

    /// True once, when AVPlayer's first picture is on the layer.
    pub fn take_picture(&self) -> bool {
        #[cfg(target_os = "macos")]
        if !self.picture.get()
            && self
                .engine
                .borrow()
                .as_ref()
                .is_some_and(mac::Engine::ready_for_display)
        {
            self.picture.set(true);
            return true;
        }
        false
    }

    pub fn media_rows(&self) -> Option<Vec<(&'static str, String)>> {
        #[cfg(target_os = "macos")]
        {
            self.engine.borrow().as_ref().map(mac::Engine::media_rows)
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    pub fn dropped_frames(&self) -> Option<Option<u64>> {
        #[cfg(target_os = "macos")]
        {
            self.engine
                .borrow()
                .as_ref()
                .map(mac::Engine::dropped_frames)
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    pub fn display_size(&self) -> Option<Option<(u32, u32)>> {
        #[cfg(target_os = "macos")]
        {
            self.engine.borrow().as_ref().map(mac::Engine::display_size)
        }
        #[cfg(not(target_os = "macos"))]
        None
    }
}

/// The codec name libmpv would report for a FourCC.
fn codec_name(code: u32) -> String {
    let bytes = code.to_be_bytes();
    let tag = String::from_utf8_lossy(&bytes).trim().to_owned();
    match tag.as_str() {
        "avc1" | "avc3" => "h264",
        "hvc1" | "hev1" => "hevc",
        "ap4h" | "ap4x" | "apch" | "apcn" | "apcs" | "apco" => "prores",
        "av01" => "av1",
        "vp09" => "vp9",
        "aac" => "aac",
        ".mp3" => "mp3",
        "ac-3" => "ac3",
        "ec-3" => "eac3",
        "alac" => "alac",
        "lpcm" => "pcm",
        "Opus" | "opus" => "opus",
        "fLaC" => "flac",
        _ => return tag,
    }
    .to_owned()
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use super::{
        Action, AudioSwitch, Geometry, LayerFilter, Meaning, Target, VideoSize, codec_name,
        uses_hls,
    };
    use crate::audio_dsp::volume_amplitude;
    use crate::audio_tap::Tap;
    use crate::av_deinterlace::Deinterlacer;
    use crate::av_software_video::SoftwareVideo;
    use crate::gpu_present::CGSize;
    use crate::mkv_hls::{Local, Server};
    use crate::native_subtitles::{Subtitles, mov};
    use crate::playback::{Chapter, PlaybackSnapshot, PlayerEvent, Track, VideoLayer};
    use crate::player_prefs::AudioEffects;
    use crate::subtitles::{Display, Frame, Wake};
    use crate::video_geometry::mac::{AffineTransform, PlayerLayer};
    use anyhow::Context;
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::{CStr, CString, c_void};
    use std::path::{Path, PathBuf};
    use std::ptr::NonNull;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Once, OnceLock};
    use std::time::{Duration, Instant};

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default)]
    pub struct CMTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    // SAFETY: CoreMedia's CMTime, an anonymous struct of these four fields.
    unsafe impl Encode for CMTime {
        const ENCODING: Encoding = Encoding::Struct(
            "?",
            &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING],
        );
    }
    // SAFETY: a pointer to the struct above.
    unsafe impl RefEncode for CMTime {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
    }

    #[repr(C)]
    struct CMVideoDimensions {
        width: i32,
        height: i32,
    }

    #[repr(C)]
    struct CGImage {
        _private: [u8; 0],
    }
    // SAFETY: CGImageRef is a pointer to the opaque struct CGImage.
    unsafe impl RefEncode for CGImage {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
    }

    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {
        fn CMTimeGetSeconds(time: CMTime) -> f64;
        fn CMTimeMakeWithSeconds(seconds: f64, timescale: i32) -> CMTime;
        static kCMTimeZero: CMTime;
        static kCMTimePositiveInfinity: CMTime;
        fn CMFormatDescriptionGetMediaSubType(description: *const c_void) -> u32;
        fn CMFormatDescriptionGetExtensions(description: *const c_void) -> *mut AnyObject;
        fn CMVideoFormatDescriptionCreate(
            allocator: *const c_void,
            codec: u32,
            width: i32,
            height: i32,
            extensions: *const c_void,
            description: *mut *mut c_void,
        ) -> i32;
        fn CMVideoFormatDescriptionGetDimensions(description: *const c_void) -> CMVideoDimensions;
        fn CMVideoFormatDescriptionGetPresentationDimensions(
            description: *const c_void,
            use_pixel_aspect_ratio: u8,
            use_clean_aperture: u8,
        ) -> CGSize;
    }

    #[link(name = "VideoToolbox", kind = "framework")]
    unsafe extern "C" {
        fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
        fn VTRegisterSupplementalVideoDecoderIfAvailable(codec: u32);
        fn VTDecompressionSessionCreate(
            allocator: *const c_void,
            description: *const c_void,
            decoder: *const c_void,
            image_buffer_attributes: *const c_void,
            callback: *const c_void,
            session: *mut *mut c_void,
        ) -> i32;
        fn VTDecompressionSessionInvalidate(session: *mut c_void);
    }

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageRelease(image: *mut CGImage);
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(
            url: *const c_void,
            kind: *const c_void,
            count: usize,
            options: *const c_void,
        ) -> *mut c_void;
        fn CGImageDestinationAddImage(
            destination: *mut c_void,
            image: *mut CGImage,
            properties: *const c_void,
        );
        fn CGImageDestinationFinalize(destination: *mut c_void) -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    pub(crate) fn ns_string(text: &str) -> *mut AnyObject {
        let text = CString::new(text).unwrap_or_default();
        // SAFETY: a NUL-terminated UTF-8 string; the result is autoreleased.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    pub(crate) fn rust_string(string: *mut AnyObject) -> String {
        if string.is_null() {
            return String::new();
        }
        // SAFETY: an NSString; UTF8String lives as long as the string.
        unsafe {
            let text: *const std::ffi::c_char = msg_send![string, UTF8String];
            if text.is_null() {
                String::new()
            } else {
                CStr::from_ptr(text).to_string_lossy().into_owned()
            }
        }
    }

    pub(crate) fn seconds(time: CMTime) -> f64 {
        // SAFETY: a plain value conversion.
        let seconds = unsafe { CMTimeGetSeconds(time) };
        if seconds.is_finite() { seconds } else { 0. }
    }

    pub(crate) fn file_url(path: &Path) -> Option<*mut AnyObject> {
        let path = path.to_str()?;
        // SAFETY: an autoreleased NSURL from an NSString path.
        let url: *mut AnyObject =
            unsafe { msg_send![class!(NSURL), fileURLWithPath: ns_string(path)] };
        (!url.is_null()).then_some(url)
    }

    pub(crate) unsafe fn tracks(asset: *mut AnyObject, kind: &str) -> Vec<*mut AnyObject> {
        // SAFETY: guaranteed by the caller: a live AVAsset.
        unsafe {
            let array: *mut AnyObject = msg_send![asset, tracksWithMediaType: ns_string(kind)];
            if array.is_null() {
                return Vec::new();
            }
            let count: usize = msg_send![array, count];
            (0..count)
                .map(|index| msg_send![array, objectAtIndex: index])
                .collect()
        }
    }

    unsafe fn format_description(track: *mut AnyObject) -> Option<*const c_void> {
        // SAFETY: guaranteed by the caller: a live AVAssetTrack.
        unsafe {
            let descriptions: *mut AnyObject = msg_send![track, formatDescriptions];
            if descriptions.is_null() {
                return None;
            }
            let count: usize = msg_send![descriptions, count];
            if count == 0 {
                return None;
            }
            let first: *mut AnyObject = msg_send![descriptions, objectAtIndex: 0usize];
            Some(first.cast_const().cast())
        }
    }

    pub(crate) unsafe fn subtype(track: *mut AnyObject) -> u32 {
        // SAFETY: guaranteed by the caller: a live AVAssetTrack.
        unsafe {
            format_description(track).map_or(0, |desc| CMFormatDescriptionGetMediaSubType(desc))
        }
    }

    /// What Flick shows of a file AVPlayer plays.
    pub struct Probe {
        duration: f64,
        video: VideoSize,
        /// Flagged as two fields, for automatic deinterlacing.
        interlaced: bool,
        fps: f64,
        bitrate: f64,
        video_codec: String,
        audio: Option<(String, String)>,
        subtitles: Vec<mov::TextTrack>,
    }

    /// The file's facts, when AVPlayer plays it as Flick needs: a playable
    /// local file with one video track the hardware decodes, at most one
    /// sound track, supported text subtitles, and no chapters.
    fn probe(path: &Path) -> Option<Probe> {
        autoreleasepool(|_| {
            let url = file_url(path)?;
            // SAFETY: AVFoundation calls on autoreleased objects inside the pool.
            unsafe {
                let asset: *mut AnyObject = msg_send![
                    class!(AVURLAsset),
                    URLAssetWithURL: url,
                    options: std::ptr::null_mut::<AnyObject>()
                ];
                probe_asset(asset)
            }
        })
    }

    /// Attaches the audio tap to the item's first sound track.
    unsafe fn attach_tap(item: *mut AnyObject) -> Option<Tap> {
        // SAFETY: guaranteed by the caller: a live AVPlayerItem.
        unsafe {
            let asset: *mut AnyObject = msg_send![item, asset];
            let track = NonNull::new(*tracks(asset, "soun").first()?)?;
            Tap::attach(NonNull::new(item)?, track)
        }
    }

    /// Remuxed MPEG-2 video's sample entry, `mp4v`.
    const MPEG2_ENTRY: u32 = u32::from_be_bytes(*b"mp4v");

    /// Whether VideoToolbox decodes MPEG-2 (in software on Apple silicon).
    fn mpeg2_decodable() -> bool {
        static DECODABLE: OnceLock<bool> = OnceLock::new();
        *DECODABLE.get_or_init(|| {
            // SAFETY: CoreMedia and VideoToolbox objects created and released
            // here; a null callback is allowed when no frame is decoded.
            unsafe {
                let mut description = std::ptr::null_mut();
                let codec = u32::from_be_bytes(*b"mp2v");
                if CMVideoFormatDescriptionCreate(
                    std::ptr::null(),
                    codec,
                    720,
                    576,
                    std::ptr::null(),
                    &mut description,
                ) != 0
                {
                    return false;
                }
                let mut session = std::ptr::null_mut();
                let status = VTDecompressionSessionCreate(
                    std::ptr::null(),
                    description,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    &mut session,
                );
                if !session.is_null() {
                    VTDecompressionSessionInvalidate(session);
                    CFRelease(session);
                }
                CFRelease(description);
                status == 0
            }
        })
    }

    /// Whether a format description says its frames hold two fields.
    ///
    /// # Safety
    /// `description` is a live CMVideoFormatDescription.
    unsafe fn two_fields(description: *const c_void) -> bool {
        // SAFETY: guaranteed by the caller; the extensions are a dictionary
        // the description owns.
        unsafe {
            let extensions = CMFormatDescriptionGetExtensions(description);
            if extensions.is_null() {
                return false;
            }
            let count: *mut AnyObject =
                msg_send![extensions, objectForKey: ns_string("FieldCount")];
            if count.is_null() {
                return false;
            }
            let count: isize = msg_send![count, integerValue];
            count == 2
        }
    }

    /// Whether Flick decodes a remuxed file's video itself while AVPlayer
    /// gets only its sound: MPEG-2 and interlaced H.264, which VideoToolbox
    /// decodes only in software, when the bundled libavcodec opens its
    /// decoder (see `av_software_video`). Played that way, 1080i took
    /// about half the CPU AVPlayer's own decoding did. For comparisons,
    /// `FLICK_AV_SOFTWARE_VIDEO=0` leaves the video to AVPlayer.
    fn decodes_video_itself(mkv: &Local) -> bool {
        let codec = mkv.video_codec();
        let wanted = std::env::var("FLICK_AV_SOFTWARE_VIDEO").as_deref() != Ok("0")
            && ((codec == u32::from_be_bytes(*b"avc1") && mkv.interlaced())
                || codec == MPEG2_ENTRY);
        wanted
            && mkv.video_decoder().is_some_and(|(name, extradata)| {
                crate::ffmpeg_rt::Decoder::video(name, &extradata)
                    .inspect_err(|error| tracing::info!(%error, "Leaving the video to AVPlayer"))
                    .is_ok()
            })
    }

    fn hardware_decode_supported(codec: u32) -> bool {
        const VP9: u32 = u32::from_be_bytes(*b"vp09");
        static REGISTER_VP9: Once = Once::new();
        if codec == VP9 {
            // SAFETY: VideoToolbox takes a plain FourCC and registers once per process.
            REGISTER_VP9
                .call_once(|| unsafe { VTRegisterSupplementalVideoDecoderIfAvailable(VP9) });
        }
        // SAFETY: VideoToolbox takes a plain FourCC.
        unsafe { VTIsHardwareDecodeSupported(codec) != 0 }
    }

    thread_local! {
        /// The file `can_play` last opened, for `Engine::open` to take
        /// rather than reading a recording through again.
        static OPENED: std::cell::RefCell<Option<(PathBuf, Local)>> =
            const { std::cell::RefCell::new(None) };
    }

    fn open_mkv(path: &Path) -> anyhow::Result<Local> {
        if let Some((opened, mkv)) = OPENED.take()
            && opened == path
        {
            return Ok(mkv);
        }
        let mkv = Local::open(path)?;
        let codec = mkv.video_codec();
        anyhow::ensure!(
            if codec == MPEG2_ENTRY {
                mpeg2_decodable()
            } else {
                hardware_decode_supported(codec)
            },
            "VideoToolbox does not support this video codec"
        );
        Ok(mkv)
    }

    pub fn can_play(path: &Path) -> bool {
        if uses_hls(path) {
            match open_mkv(path) {
                Ok(mkv) => {
                    OPENED.set(Some((path.to_owned(), mkv)));
                    true
                }
                Err(error) => {
                    tracing::debug!(%error, "Using libmpv for a file AVPlayer gets as HLS");
                    false
                }
            }
        } else {
            probe(path).is_some()
        }
    }

    unsafe fn probe_asset(asset: *mut AnyObject) -> Option<Probe> {
        // SAFETY: guaranteed by the caller: a live AVAsset.
        unsafe {
            if asset.is_null() {
                return None;
            }
            let playable: bool = msg_send![asset, isPlayable];
            let video = tracks(asset, "vide");
            let audio = tracks(asset, "soun");
            let chapters: *mut AnyObject = msg_send![asset, availableChapterLocales];
            let chapters: usize = if chapters.is_null() {
                0
            } else {
                msg_send![chapters, count]
            };
            if !playable || video.len() != 1 || audio.len() > 1 || chapters > 0 {
                return None;
            }
            let subtitles = mov::probe(asset)?;
            let description = format_description(video[0])?;
            let codec = CMFormatDescriptionGetMediaSubType(description);
            if !hardware_decode_supported(codec) {
                return None;
            }
            let duration: CMTime = msg_send![asset, duration];
            let duration = seconds(duration);
            let stored = CMVideoFormatDescriptionGetDimensions(description);
            let square = CMVideoFormatDescriptionGetPresentationDimensions(description, 0, 0);
            let display = CMVideoFormatDescriptionGetPresentationDimensions(description, 1, 0);
            let par = (display.width * square.height) / (display.height * square.width);
            let transform: AffineTransform = msg_send![video[0], preferredTransform];
            let rotation = transform.b.atan2(transform.a).to_degrees().round() as i32;
            let fps: f32 = msg_send![video[0], nominalFrameRate];
            let bitrate: f32 = msg_send![video[0], estimatedDataRate];
            let audio = audio.first().map(|track| {
                let language: *mut AnyObject = msg_send![*track, languageCode];
                (codec_name(subtype(*track)), rust_string(language))
            });
            let interlaced = two_fields(description);
            (duration > 0.).then(|| Probe {
                duration,
                interlaced,
                video: VideoSize {
                    pixels: (stored.width.max(0) as u32, stored.height.max(0) as u32),
                    pixel_aspect: if par.is_finite() && par > 0. { par } else { 1. },
                    rotation: rotation.rem_euclid(360) as u16,
                },
                fps: f64::from(fps),
                bitrate: f64::from(bitrate),
                video_codec: codec_name(codec),
                audio,
                subtitles,
            })
        }
    }

    pub struct Engine {
        path: PathBuf,
        probe: Probe,
        player: *mut AnyObject,
        item: *mut AnyObject,
        layer: PlayerLayer,
        mkv: Option<Server>,
        timeline_offset: f64,
        tracks: Vec<Track>,
        pub subtitles: Subtitles,
        subtitle_observer: *mut AnyObject,
        chapters: Vec<Chapter>,
        paused: bool,
        volume: f64,
        volume_limit: f64,
        audio_tap: Option<Tap>,
        audio_effects: AudioEffects,
        muted: bool,
        speed: f64,
        pitch_correction: bool,
        loop_file: bool,
        loaded: bool,
        failed: bool,
        ended: bool,
        /// Where a seek is going, reported until AVPlayer gets there, as
        /// libmpv's player reports it at once.
        seeking: Option<(f64, Instant, Arc<AtomicBool>)>,
        /// An audio rendition chosen before the item loaded.
        pending_audio: Option<usize>,
        /// The audio track switched to, by libmpv's ID, for a handover.
        switched_audio: Option<i64>,
        /// Deinterlaces interlaced video while automatic deinterlacing is
        /// on.
        deinterlacer: Option<Deinterlacer>,
        /// Automatic deinterlacing is on.
        deinterlace: bool,
        /// Flick's own decoder, for MPEG-2 and interlaced H.264, which then
        /// reach AVPlayer as sound alone; see `decodes_video_itself`.
        software: Option<SoftwareVideo>,
    }

    impl Engine {
        pub fn open(
            path: &Path,
            host: &VideoLayer,
            from: &PlaybackSnapshot,
            audio_effects: AudioEffects,
            volume_limit: u32,
            deinterlace: bool,
        ) -> anyhow::Result<Self> {
            let mut software_video = false;
            let (mkv, timeline_offset, mut tracks, chapters, mkv_probe, mkv_subtitles) =
                if uses_hls(path) {
                    let mut mkv = open_mkv(path)?;
                    software_video = decodes_video_itself(&mkv);
                    if software_video {
                        mkv.without_video();
                    }
                    let tracks = std::mem::take(mkv.tracks());
                    let video = tracks
                        .iter()
                        .find(|track| track.kind == "video")
                        .context("Missing MKV video")?;
                    let audio = tracks
                        .iter()
                        .find(|track| track.kind == "audio" && track.selected)
                        .context("Missing MKV audio")?;
                    let probe = Probe {
                        duration: mkv.duration(),
                        interlaced: mkv.interlaced(),
                        video: VideoSize {
                            pixels: (video.width, video.height),
                            pixel_aspect: mkv.pixel_aspect(),
                            rotation: video.rotation,
                        },
                        fps: mkv.fps(),
                        bitrate: mkv.bitrate(),
                        video_codec: if mkv.video_codec() == MPEG2_ENTRY {
                            "mpeg2video".into()
                        } else {
                            codec_name(mkv.video_codec())
                        },
                        audio: Some((
                            audio.codec.clone().unwrap_or_default(),
                            audio.language.clone(),
                        )),
                        subtitles: Vec::new(),
                    };
                    let chapters = mkv.take_chapters();
                    let offset = mkv.time_offset();
                    let subtitles = mkv.take_subtitles();
                    (
                        Some(Server::start(mkv)?),
                        offset,
                        tracks,
                        chapters,
                        Some(probe),
                        subtitles,
                    )
                } else {
                    (None, 0., Vec::new(), Vec::new(), None, None)
                };
            autoreleasepool(|_| {
                let url = if let Some(server) = &mkv {
                    // SAFETY: the URL and its string are autoreleased.
                    unsafe { msg_send![class!(NSURL), URLWithString: ns_string(server.url())] }
                } else {
                    file_url(path)
                        .ok_or_else(|| anyhow::anyhow!("The file's path can't be opened"))?
                };
                // SAFETY: AVFoundation objects are retained here and released
                // in Drop; the host layer is live for the proxy's lifetime.
                unsafe {
                    let asset: *mut AnyObject = msg_send![
                        class!(AVURLAsset),
                        URLAssetWithURL: url,
                        options: std::ptr::null_mut::<AnyObject>()
                    ];
                    let mut probe = mkv_probe
                        .or_else(|| probe_asset(asset))
                        .ok_or_else(|| anyhow::anyhow!("AVFoundation can't play this file"))?;
                    let mut embedded = Vec::new();
                    tracks.retain(|track| {
                        if track.kind == "sub" {
                            embedded.push(track.clone());
                            false
                        } else {
                            true
                        }
                    });
                    embedded.extend(probe.subtitles.iter().map(|track| Track {
                        id: track.id,
                        kind: "sub".into(),
                        language: track.language.clone(),
                        codec: Some("mov_text".into()),
                        ..Default::default()
                    }));
                    let subtitles = Subtitles::new(
                        path,
                        embedded,
                        mkv_subtitles,
                        std::mem::take(&mut probe.subtitles),
                        Some(probe.video.pixels),
                    );
                    let item: *mut AnyObject =
                        msg_send![class!(AVPlayerItem), playerItemWithAsset: asset];
                    let needs_tap = from.volume > 100. || !audio_effects.is_flat();
                    let audio_tap = if needs_tap && mkv.is_none() && probe.audio.is_some() {
                        attach_tap(item)
                    } else {
                        None
                    };
                    anyhow::ensure!(
                        !needs_tap
                            || (mkv.is_none()
                                && (probe.audio.is_none()
                                    || audio_tap
                                        .as_ref()
                                        .is_some_and(|tap| tap.supports(audio_effects)))),
                        "Audio settings require libmpv for this file"
                    );
                    if let Some(tap) = &audio_tap {
                        tap.set_effects(audio_effects);
                    }
                    let _: *mut AnyObject = msg_send![item, retain];
                    if mkv.is_some() {
                        // Segments come from this computer as fast as asked:
                        // a few seconds ahead is enough, where AVPlayer's own
                        // choice for HLS held a minute of 4K in memory.
                        let _: () = msg_send![item, setPreferredForwardBufferDuration: 8.0f64];
                    }
                    let player: *mut AnyObject =
                        msg_send![class!(AVPlayer), playerWithPlayerItem: item];
                    let _: *mut AnyObject = msg_send![player, retain];
                    let _: () =
                        msg_send![player, setAppliesMediaSelectionCriteriaAutomatically: false];
                    let legible: *mut AnyObject = msg_send![
                        asset, mediaSelectionGroupForMediaCharacteristic: ns_string("AVMediaCharacteristicLegible")
                    ];
                    if !legible.is_null() {
                        let _: () = msg_send![item, selectMediaOption: std::ptr::null_mut::<AnyObject>(), inMediaSelectionGroup: legible];
                    }
                    // Hold the last frame at the end, as libmpv's keep-open does.
                    let _: () = msg_send![player, setActionAtItemEnd: 1isize];
                    let layer = PlayerLayer::new(player);
                    let host = host.raw();
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![host, addSublayer: layer.root()];
                    let _: () = msg_send![transaction, commit];
                    let mut engine = Self {
                        path: path.to_owned(),
                        probe,
                        player,
                        item,
                        layer,
                        mkv,
                        timeline_offset,
                        tracks,
                        subtitles,
                        subtitle_observer: std::ptr::null_mut(),
                        chapters,
                        // A load plays, as libmpv's does.
                        paused: false,
                        volume: from.volume,
                        volume_limit: f64::from(volume_limit),
                        audio_tap,
                        audio_effects,
                        muted: from.muted,
                        speed: from.speed,
                        pitch_correction: true,
                        loop_file: from.loop_file,
                        loaded: false,
                        failed: false,
                        ended: false,
                        seeking: None,
                        pending_audio: None,
                        switched_audio: None,
                        deinterlacer: None,
                        deinterlace,
                        software: None,
                    };
                    engine.apply_sound();
                    engine.apply_rate();
                    if software_video {
                        engine.start_software_video()?;
                    } else {
                        engine.set_deinterlace(deinterlace);
                    }
                    Ok(engine)
                }
            })
        }

        pub fn player_object(&self) -> usize {
            self.player as usize
        }

        /// The time between frames, in seconds.
        fn frame_seconds(&self) -> f64 {
            if self.probe.fps > 0. {
                1. / self.probe.fps
            } else {
                0.04
            }
        }

        /// Starts Flick's own decoder for a file opened without video for
        /// AVPlayer (see `decodes_video_itself`), showing its pictures over
        /// the player layer from the start.
        fn start_software_video(&mut self) -> anyhow::Result<()> {
            // SAFETY: the item is retained until Drop, which stops the
            // decoder first.
            let software = unsafe {
                SoftwareVideo::start(
                    &self.path,
                    self.item,
                    self.frame_seconds(),
                    self.deinterlace,
                )
            }?;
            self.layer.set_overlay(software.layer());
            self.software = Some(software);
            tracing::info!("Decoding video with FFmpeg while AVFoundation plays the sound");
            Ok(())
        }

        /// Turns automatic deinterlacing on or off: it runs while on for
        /// video flagged as interlaced.
        pub fn set_deinterlace(&mut self, automatic: bool) {
            self.deinterlace = automatic;
            if let Some(software) = &self.software {
                software.set_deinterlace(automatic);
                return;
            }
            let wanted = automatic && self.probe.interlaced;
            if wanted == self.deinterlacer.is_some() {
                return;
            }
            if !wanted {
                self.layer.set_overlay(std::ptr::null_mut());
                self.deinterlacer = None;
                return;
            }
            // SAFETY: the item is retained until Drop, which stops the
            // deinterlacer first.
            match unsafe { Deinterlacer::start(self.item, self.frame_seconds()) } {
                Ok(deinterlacer) => {
                    self.layer.set_overlay(deinterlacer.layer());
                    self.deinterlacer = Some(deinterlacer);
                    tracing::info!("Deinterlacing interlaced video on the GPU");
                }
                Err(error) => tracing::warn!(%error, "Could not deinterlace on the GPU"),
            }
        }

        pub fn video_size(&self) -> VideoSize {
            self.probe.video
        }

        pub fn place(&self, scale: f64, geometry: Geometry) {
            self.layer.place(scale, self.video_size(), geometry);
        }

        /// Sets the Core Image filters the compositor applies to the
        /// picture; none removes them.
        pub fn set_filters(&self, filters: &[LayerFilter]) {
            autoreleasepool(|_| {
                // SAFETY: Core Image and Core Animation objects made and
                // set on the main thread; the layer is live and retained.
                unsafe {
                    let list: *mut AnyObject = msg_send![class!(NSMutableArray), array];
                    for filter in filters {
                        let made: *mut AnyObject =
                            msg_send![class!(CIFilter), filterWithName: ns_string(filter.name)];
                        if made.is_null() {
                            tracing::warn!(name = filter.name, "Core Image has no such filter");
                            continue;
                        }
                        let _: () = msg_send![made, setDefaults];
                        for (key, value) in &filter.inputs {
                            let number: *mut AnyObject =
                                msg_send![class!(NSNumber), numberWithDouble: *value];
                            let _: () = msg_send![made, setValue: number, forKey: ns_string(key)];
                        }
                        let _: () = msg_send![list, addObject: made];
                    }
                    let count: usize = msg_send![list, count];
                    let list = if count == 0 {
                        std::ptr::null_mut()
                    } else {
                        list
                    };
                    let transaction = class!(CATransaction);
                    let _: () = msg_send![transaction, begin];
                    let _: () = msg_send![transaction, setDisableActions: true];
                    let _: () = msg_send![self.layer.video, setFilters: list];
                    let _: () = msg_send![transaction, commit];
                }
            });
        }

        pub fn is_mkv(&self) -> bool {
            self.mkv.is_some()
        }

        /// Switches to audio track `value` (libmpv's ID) when it is an HLS
        /// rendition, keeping the picture, position, pause and subtitles.
        pub(super) fn switch_audio(&mut self, value: &str) -> AudioSwitch {
            let selected = self
                .tracks
                .iter()
                .find(|track| track.kind == "audio" && track.selected)
                .map(|track| track.id);
            let renditions: Vec<i64> = self
                .mkv
                .as_ref()
                .map(|server| server.renditions().iter().map(|r| r.id).collect())
                .unwrap_or_default();
            let switch = super::audio_switch(value, selected, &renditions);
            let AudioSwitch::Rendition(index) = switch else {
                return switch;
            };
            if self.loaded && !self.select_rendition(index) {
                return AudioSwitch::Handover;
            }
            // Before the item loads, the choice waits for it.
            self.pending_audio = (!self.loaded).then_some(index);
            let id = renditions[index];
            super::select_track(&mut self.tracks, "audio", id);
            if let Some(track) = self
                .tracks
                .iter()
                .find(|track| track.kind == "audio" && track.id == id)
            {
                self.probe.audio = Some((
                    track.codec.clone().unwrap_or_default(),
                    track.language.clone(),
                ));
            }
            self.switched_audio = Some(id);
            tracing::info!(id, "Switched the audio track in AVFoundation");
            switch
        }

        /// Selects audio rendition `index` in AVPlayer's audible group,
        /// whose options are in the playlist's order.
        fn select_rendition(&self, index: usize) -> bool {
            let expected = self
                .mkv
                .as_ref()
                .map_or(0, |server| server.renditions().len());
            autoreleasepool(|_| {
                // SAFETY: the item and its asset are live and loaded; the
                // group and options are autoreleased in this pool.
                unsafe {
                    let asset: *mut AnyObject = msg_send![self.item, asset];
                    let group: *mut AnyObject = msg_send![
                        asset,
                        mediaSelectionGroupForMediaCharacteristic: ns_string("AVMediaCharacteristicAudible")
                    ];
                    if group.is_null() {
                        return false;
                    }
                    let options: *mut AnyObject = msg_send![group, options];
                    let count: usize = msg_send![options, count];
                    if count != expected || index >= count {
                        tracing::warn!(
                            count,
                            expected,
                            "AVFoundation lists other audio renditions"
                        );
                        return false;
                    }
                    let option: *mut AnyObject = msg_send![options, objectAtIndex: index];
                    let _: () = msg_send![self.item, selectMediaOption: option, inMediaSelectionGroup: group];
                    true
                }
            })
        }

        /// The command that makes libmpv play the audio track chosen here,
        /// for a handover after a switch.
        pub fn audio_replay(&self) -> Option<Vec<String>> {
            self.switched_audio
                .map(|id| vec!["set".into(), "aid".into(), id.to_string()])
        }

        fn apply_sound(&self) {
            // Tests that send libmpv to the null audio device keep AVPlayer
            // silent too.
            let silent = std::env::var("FLICK_AUDIO").as_deref() == Ok("null");
            if let Some(tap) = &self.audio_tap {
                tap.set_volume(self.volume);
            }
            // SAFETY: the player is live.
            unsafe {
                let _: () =
                    msg_send![self.player, setVolume: volume_amplitude(self.volume.min(100.))];
                let _: () = msg_send![self.player, setMuted: self.muted || silent];
            }
        }

        fn can_process_audio(&self, effects: AudioEffects) -> bool {
            self.probe.audio.is_none()
                || self
                    .audio_tap
                    .as_ref()
                    .is_some_and(|tap| tap.supports(effects))
        }

        /// Whether AVPlayer can play at `volume` with `effects`. The audio
        /// tap is attached the first time they need it, so playback without
        /// them keeps AVPlayer's own audio path. AVFoundation runs no taps
        /// on HLS, which MKV and WebM play through.
        fn prepare_audio(&mut self, volume: f64, effects: AudioEffects) -> bool {
            if volume <= 100. && effects.is_flat() {
                return true;
            }
            if self.audio_tap.is_none() && self.mkv.is_none() && self.probe.audio.is_some() {
                // SAFETY: the item is live and retained, on the main thread.
                self.audio_tap = autoreleasepool(|_| unsafe { attach_tap(self.item) });
                if let Some(tap) = &self.audio_tap {
                    tracing::debug!("Attached the AVFoundation audio tap");
                    tap.set_effects(self.audio_effects);
                    tap.set_volume(self.volume);
                }
            }
            self.mkv.is_none() && self.can_process_audio(effects)
        }

        pub fn prepare_volume(&mut self, volume: f64) -> bool {
            self.prepare_audio(volume, self.audio_effects)
        }

        pub fn set_audio_effects(&mut self, effects: AudioEffects) -> bool {
            if !self.prepare_audio(self.volume, effects) {
                return false;
            }
            self.audio_effects = effects;
            if let Some(tap) = &self.audio_tap {
                tap.set_effects(effects);
            }
            true
        }

        /// The tap found an audio format it can't process while the
        /// settings need it.
        pub fn unsupported_audio(&self) -> bool {
            (self.volume > 100. || !self.audio_effects.is_flat())
                && !self.can_process_audio(self.audio_effects)
        }

        pub fn volume_after_step(&self, step: f64) -> f64 {
            (self.volume + step).clamp(0., self.volume_limit)
        }

        fn apply_rate(&self) {
            let algorithm = if self.pitch_correction {
                "Spectral"
            } else {
                "Varispeed"
            };
            autoreleasepool(|_| {
                // SAFETY: the player and item are live.
                unsafe {
                    let _: () =
                        msg_send![self.item, setAudioTimePitchAlgorithm: ns_string(algorithm)];
                    let rate = if self.paused { 0. } else { self.speed as f32 };
                    let _: () = msg_send![self.player, setRate: rate];
                }
            });
        }

        pub(super) fn apply(&mut self, meaning: Meaning) {
            match meaning {
                Meaning::Pause(paused) => {
                    if !paused && self.ended {
                        self.seek_to(0., true);
                    }
                    self.paused = paused;
                    self.apply_rate();
                }
                Meaning::Volume(volume) => {
                    self.volume = volume;
                    self.apply_sound();
                }
                Meaning::VolumeLimit(limit) => self.volume_limit = limit,
                Meaning::Mute(muted) => {
                    self.muted = muted;
                    self.apply_sound();
                }
                Meaning::Speed(speed) => {
                    self.speed = speed;
                    self.apply_rate();
                }
                Meaning::PitchCorrection(on) => {
                    self.pitch_correction = on;
                    self.apply_rate();
                }
                Meaning::Loop(on) => self.loop_file = on,
                Meaning::AudioDevice(device) => autoreleasepool(|_| {
                    let id = device.map_or(std::ptr::null_mut(), |id| ns_string(&id));
                    // SAFETY: the player is live; nil means the system's output.
                    unsafe {
                        let _: () = msg_send![self.player, setAudioOutputDeviceUniqueID: id];
                    }
                }),
                Meaning::Deinterlace(automatic) => self.set_deinterlace(automatic),
                Meaning::Neutral | Meaning::NeedsLibmpv => {}
            }
        }

        fn position(&self) -> f64 {
            // SAFETY: the player is live.
            (seconds(unsafe { msg_send![self.player, currentTime] }) - self.timeline_offset).max(0.)
        }

        fn seek_to(&mut self, target: f64, exact: bool) {
            let target = target.clamp(0., self.probe.duration);
            self.ended = false;
            let complete = Arc::new(AtomicBool::new(false));
            if let Some(software) = &self.software {
                software.seek(target + self.timeline_offset, complete.clone());
            }
            self.seeking = Some((target, Instant::now(), complete.clone()));
            let completion = block2::RcBlock::new(move |_: objc2::runtime::Bool| {
                complete.store(true, Ordering::Release);
            });
            // SAFETY: the player is live; CMTimes are plain values.
            unsafe {
                let time = CMTimeMakeWithSeconds(target + self.timeline_offset, 600);
                let tolerance = if exact {
                    kCMTimeZero
                } else {
                    kCMTimePositiveInfinity
                };
                let _: () = msg_send![
                    self.player,
                    seekToTime: time,
                    toleranceBefore: tolerance,
                    toleranceAfter: tolerance,
                    completionHandler: &*completion
                ];
            }
        }

        pub(super) fn run(&mut self, action: Action) -> anyhow::Result<()> {
            match action {
                Action::Seek { target, exact } => {
                    let from = self
                        .seeking
                        .as_ref()
                        .map_or_else(|| self.position(), |(at, _, _)| *at);
                    let target = match target {
                        Target::Absolute(at) => at,
                        Target::Relative(by) => from + by,
                        Target::Percent(percent) => self.probe.duration * percent / 100.,
                    };
                    self.seek_to(target, exact);
                }
                Action::TogglePause => self.apply(Meaning::Pause(!self.paused)),
                Action::ToggleMute => self.apply(Meaning::Mute(!self.muted)),
                Action::Step(count) => {
                    self.paused = true;
                    self.apply_rate();
                    if self.software.is_some() {
                        // AVPlayer has no video frames to step through.
                        let from = self
                            .seeking
                            .as_ref()
                            .map_or_else(|| self.position(), |(at, _, _)| *at);
                        self.seek_to(from + count as f64 * self.frame_seconds(), true);
                    } else {
                        // SAFETY: the item is live.
                        unsafe {
                            let _: () = msg_send![self.item, stepByCount: count];
                        }
                    }
                }
                Action::AddSpeed(step) => {
                    let speed = (self.speed + step).clamp(0.25, 4.);
                    self.apply(Meaning::Speed(speed));
                }
                Action::AddChapter(step) => {
                    if let Some(last) = self.chapters.len().checked_sub(1) {
                        let at = self
                            .seeking
                            .as_ref()
                            .map_or_else(|| self.position(), |(at, _, _)| *at);
                        let current =
                            self.chapters.partition_point(|chapter| chapter.time <= at) as i64 - 1;
                        let next = current.saturating_add(step).clamp(0, last as i64);
                        self.seek_to(self.chapters[next as usize].time, true);
                    }
                }
                Action::Screenshot(output) => self.screenshot(output),
                Action::Stop | Action::Ignore | Action::NeedsLibmpv => {}
            }
            Ok(())
        }

        /// Writes the frame at the current time to `output`, at the video's
        /// own size and upright, as libmpv's screenshot does, on a thread
        /// of its own.
        fn screenshot(&self, output: PathBuf) {
            let path = self.path.clone();
            let at = self.position();
            let _ = std::thread::Builder::new()
                .name("flick-av-screenshot".into())
                .spawn(move || {
                    if let Err(error) = write_frame(&path, at, &output) {
                        tracing::warn!(%error, "Could not save the screenshot");
                    }
                });
        }

        pub fn ready_for_display(&self) -> bool {
            // SAFETY: the layer is live.
            let ready: bool = unsafe { msg_send![self.layer.video, isReadyForDisplay] };
            ready
                || self.deinterlacer.as_ref().is_some_and(Deinterlacer::shown)
                || self.software.as_ref().is_some_and(SoftwareVideo::shown)
        }

        pub fn events(&mut self) -> Vec<PlayerEvent> {
            let mut events = Vec::new();
            // SAFETY: the item is live.
            let status: isize = unsafe { msg_send![self.item, status] };
            if status == 1 && !self.loaded {
                self.loaded = true;
                if let Some(index) = self.pending_audio.take()
                    && !self.select_rendition(index)
                {
                    tracing::warn!(index, "Could not choose the audio rendition");
                }
                events.push(PlayerEvent::FileLoaded);
            } else if !self.failed && self.software.as_ref().is_some_and(SoftwareVideo::failed) {
                // AVPlayer has no video to fall back on: libmpv takes over.
                self.failed = true;
                events.push(PlayerEvent::Failed(
                    "Flick's video decoder stopped".to_owned(),
                ));
            } else if status == 2 && !self.failed {
                self.failed = true;
                let message = autoreleasepool(|_| {
                    // SAFETY: the item's error is an NSError when failed.
                    unsafe {
                        let error: *mut AnyObject = msg_send![self.item, error];
                        if error.is_null() {
                            String::new()
                        } else {
                            rust_string(msg_send![error, localizedDescription])
                        }
                    }
                });
                events.push(PlayerEvent::Failed(format!("Playback failed: {message}")));
            }
            events
        }

        fn seek_target(&mut self) -> Option<f64> {
            let (target, since, complete) = self.seeking.as_ref()?;
            if complete.load(Ordering::Acquire) || since.elapsed() > Duration::from_secs(2) {
                self.seeking = None;
                None
            } else {
                Some(*target)
            }
        }

        pub fn subtitle_frame(&mut self, frame: Frame) -> Option<(Display, Option<Wake>)> {
            if self.subtitles.poll(frame.restyle) {
                return None;
            }
            if !self.subtitles.selected() {
                return Some((Display::default(), None));
            }
            let seeking = self.seek_target();
            let position = seeking.unwrap_or_else(|| self.position());
            let (display, boundary, animated) = self.subtitles.at(position, frame);
            let wake = if seeking.is_some() {
                Some(Wake::Seeking)
            } else if self.paused || self.ended {
                None
            } else if animated {
                Some(Wake::Animated)
            } else {
                boundary.map(Wake::Boundary)
            };
            Some((display, wake))
        }

        fn remove_subtitle_observer(&mut self) {
            if !self.subtitle_observer.is_null() {
                // SAFETY: this token is retained from this live player.
                unsafe {
                    let _: () = msg_send![self.player, removeTimeObserver: self.subtitle_observer];
                    let _: () = msg_send![self.subtitle_observer, release];
                }
                self.subtitle_observer = std::ptr::null_mut();
            }
        }

        pub fn watch_subtitle_boundary(
            &mut self,
            boundary: Option<f64>,
        ) -> Option<tokio::sync::oneshot::Receiver<()>> {
            self.remove_subtitle_observer();
            let boundary = boundary?;
            let (send, receive) = tokio::sync::oneshot::channel();
            let send = std::sync::Mutex::new(Some(send));
            let callback = block2::RcBlock::new(move || {
                if let Some(send) = send.lock().unwrap().take() {
                    let _ = send.send(());
                }
            });
            autoreleasepool(|_| {
                // SAFETY: the player is live; AVPlayer copies the callback.
                // A nil queue runs it on the main queue. Retain the token
                // before leaving the pool so it can be removed on seek.
                unsafe {
                    let time =
                        CMTimeMakeWithSeconds(boundary + self.timeline_offset + 0.001, 600_000);
                    let value: *mut AnyObject = msg_send![class!(NSValue), valueWithCMTime: time];
                    let times: *mut AnyObject = msg_send![class!(NSArray), arrayWithObject: value];
                    let observer: *mut AnyObject = msg_send![
                        self.player, addBoundaryTimeObserverForTimes: times,
                        queue: std::ptr::null_mut::<AnyObject>(), usingBlock: &*callback
                    ];
                    if !observer.is_null() {
                        self.subtitle_observer = msg_send![observer, retain];
                    }
                }
            });
            (!self.subtitle_observer.is_null()).then_some(receive)
        }

        pub fn snapshot(&mut self) -> PlaybackSnapshot {
            let position = self.seek_target().unwrap_or_else(|| self.position());
            let duration = self.probe.duration;
            // SAFETY: the player is live.
            let status: isize = unsafe { msg_send![self.player, timeControlStatus] };
            // AVPlayer stops a sound-only item up to a few audio frames
            // before its playlist ends: 0.12 s early for HE-AAC here.
            let tolerance = if self.software.is_some() { 0.5 } else { 0.1 };
            if self.loaded && !self.paused && status == 0 && position >= duration - tolerance {
                if self.loop_file {
                    self.seek_to(0., true);
                    self.apply_rate();
                } else {
                    // Held at the end, paused, as libmpv's keep-open.
                    self.ended = true;
                    self.paused = true;
                }
            }
            let mut tracks = vec![Track {
                id: 1,
                kind: "video".into(),
                selected: true,
                codec: Some(self.probe.video_codec.clone()),
                width: self.probe.video.pixels.0,
                height: self.probe.video.pixels.1,
                rotation: self.probe.video.rotation,
                ..Default::default()
            }];
            if let Some((codec, language)) = &self.probe.audio {
                tracks.push(Track {
                    id: 1,
                    kind: "audio".into(),
                    language: language.clone(),
                    selected: true,
                    codec: Some(codec.clone()),
                    ..Default::default()
                });
            }
            if self.is_mkv() {
                tracks.clone_from(&self.tracks);
            }
            tracks.extend(self.subtitles.tracks());
            PlaybackSnapshot {
                paused: self.paused,
                position: if self.ended { duration } else { position },
                duration,
                volume: self.volume,
                muted: self.muted,
                speed: self.speed,
                sub_delay: self.subtitles.delay,
                secondary_sid: self.subtitles.secondary(),
                tracks,
                chapters: self.chapters.clone(),
                eof: self.ended,
                loop_file: self.loop_file,
                buffering: self.loaded && !self.paused && status == 1,
                ..Default::default()
            }
        }

        pub fn media_rows(&self) -> Vec<(&'static str, String)> {
            let probe = &self.probe;
            let extension = self
                .path
                .extension()
                .map(|extension| extension.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let size = std::fs::metadata(&self.path)
                .map(|metadata| format!("{:.1} MB", metadata.len() as f64 / 1e6))
                .unwrap_or_default();
            let join = |parts: Vec<String>| {
                parts
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            let mut rows = vec![
                ("Container", join(vec![extension, size])),
                (
                    "Video",
                    join(vec![
                        probe.video_codec.clone(),
                        format!("{}×{}", probe.video.pixels.0, probe.video.pixels.1),
                        format!("{} fps", (probe.fps * 1000.).round() / 1000.),
                        format!("{:.1} Mb/s", probe.bitrate / 1e6),
                    ]),
                ),
                (
                    "Decoder",
                    if self.software.is_some() {
                        "Software (FFmpeg)"
                    } else {
                        "Hardware (AVFoundation)"
                    }
                    .to_owned(),
                ),
            ];
            if let Some((codec, _)) = &probe.audio {
                rows.push(("Audio", codec.clone()));
            }
            if let Some(dropped) = self.dropped_frames() {
                rows.push(("Dropped frames", dropped.to_string()));
            }
            rows
        }

        pub fn dropped_frames(&self) -> Option<u64> {
            autoreleasepool(|_| {
                // SAFETY: the item is live; the log's events are AVPlayerItemAccessLogEvents.
                unsafe {
                    let log: *mut AnyObject = msg_send![self.item, accessLog];
                    if log.is_null() {
                        return None;
                    }
                    let events: *mut AnyObject = msg_send![log, events];
                    let last: *mut AnyObject = msg_send![events, lastObject];
                    if last.is_null() {
                        return None;
                    }
                    let dropped: isize = msg_send![last, numberOfDroppedVideoFrames];
                    u64::try_from(dropped).ok()
                }
            })
        }

        pub fn display_size(&self) -> Option<(u32, u32)> {
            // SAFETY: the item is live.
            let size: CGSize = unsafe { msg_send![self.item, presentationSize] };
            (size.width >= 1. && size.height >= 1.)
                .then(|| (size.width.round() as u32, size.height.round() as u32))
        }
    }

    impl Drop for Engine {
        fn drop(&mut self) {
            self.remove_subtitle_observer();
            if self.deinterlacer.take().is_some() || self.software.is_some() {
                self.layer.set_overlay(std::ptr::null_mut());
            }
            // Its threads read the item's clock until they stop.
            self.software = None;
            autoreleasepool(|_| {
                // SAFETY: objects retained in `open`, released once here.
                unsafe {
                    let _: () = msg_send![self.player, pause];
                    let _: () = msg_send![self.player, release];
                    let _: () = msg_send![self.item, release];
                }
            });
        }
    }

    fn write_frame(path: &Path, at: f64, output: &Path) -> anyhow::Result<()> {
        autoreleasepool(|_| {
            let url = file_url(path).ok_or_else(|| anyhow::anyhow!("Bad video path"))?;
            let out = file_url(output).ok_or_else(|| anyhow::anyhow!("Bad screenshot path"))?;
            let kind = match output.extension().and_then(|e| e.to_str()) {
                Some("jpg" | "jpeg") => "public.jpeg",
                _ => "public.png",
            };
            // SAFETY: AVFoundation and ImageIO objects created and released
            // here; the CGImage from copyCGImageAtTime is owned (+1).
            unsafe {
                let asset: *mut AnyObject = msg_send![
                    class!(AVURLAsset),
                    URLAssetWithURL: url,
                    options: std::ptr::null_mut::<AnyObject>()
                ];
                let generator: *mut AnyObject =
                    msg_send![class!(AVAssetImageGenerator), assetImageGeneratorWithAsset: asset];
                let _: () = msg_send![generator, setAppliesPreferredTrackTransform: true];
                let _: () = msg_send![generator, setRequestedTimeToleranceBefore: kCMTimeZero];
                let _: () = msg_send![generator, setRequestedTimeToleranceAfter: kCMTimeZero];
                let time = CMTimeMakeWithSeconds(at, 600);
                let mut error: *mut AnyObject = std::ptr::null_mut();
                let image: *mut CGImage = msg_send![
                    generator,
                    copyCGImageAtTime: time,
                    actualTime: std::ptr::null_mut::<CMTime>(),
                    error: &mut error
                ];
                if image.is_null() {
                    anyhow::bail!(
                        "AVFoundation could not read the frame: {}",
                        if error.is_null() {
                            String::new()
                        } else {
                            rust_string(msg_send![error, localizedDescription])
                        }
                    );
                }
                let destination = CGImageDestinationCreateWithURL(
                    out.cast_const().cast(),
                    ns_string(kind).cast_const().cast(),
                    1,
                    std::ptr::null(),
                );
                if destination.is_null() {
                    CGImageRelease(image);
                    anyhow::bail!("Could not create {}", output.display());
                }
                CGImageDestinationAddImage(destination, image, std::ptr::null());
                let written = CGImageDestinationFinalize(destination);
                CFRelease(destination.cast_const());
                CGImageRelease(image);
                anyhow::ensure!(written, "Could not write {}", output.display());
                Ok(())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_settings_stay_and_effects_go_to_libmpv() {
        for (name, value) in [
            ("vf", ""),
            ("af", ""),
            ("glsl-shaders", ""),
            ("video-zoom", "0"),
            ("video-zoom", "0.000000"),
            ("video-rotate", "0"),
            ("video-aspect-override", "no"),
            ("deband", "no"),
            ("brightness", "0"),
            ("audio-channels", "auto-safe"),
            ("pitch", "1.000000"),
            ("aid", "1"),
            ("sid", "no"),
            ("gpu-dumb-mode", "yes"),
            ("sub-font", "Helvetica"),
        ] {
            assert_eq!(meaning(name, value), Meaning::Neutral, "{name}={value}");
        }
        for (name, value) in [
            ("vf", "hflip"),
            ("af", "lavfi=[acompressor]"),
            ("glsl-shaders", "/tmp/sepia.glsl"),
            ("video-zoom", "0.5"),
            ("video-rotate", "90"),
            ("deinterlace", "yes"),
            ("deband", "yes"),
            ("contrast", "10"),
            ("speed", "8"),
            ("audio-delay", "0.2"),
            ("aid", "2"),
            ("sub-fps", "25"),
        ] {
            assert_eq!(meaning(name, value), Meaning::NeedsLibmpv, "{name}={value}");
        }
        assert_eq!(meaning("volume", "50"), Meaning::Volume(50.));
        assert_eq!(meaning("volume", "150"), Meaning::Volume(150.));
        assert_eq!(meaning("pause", "yes"), Meaning::Pause(true));
        assert_eq!(meaning("speed", "1.5"), Meaning::Speed(1.5));
        assert_eq!(
            meaning("audio-device", "coreaudio/BuiltInSpeakerDevice"),
            Meaning::AudioDevice(Some("BuiltInSpeakerDevice".into()))
        );
        assert_eq!(meaning("audio-device", "auto"), Meaning::AudioDevice(None));
        // Automatic deinterlacing stays on AVFoundation; a chosen filter
        // comes as `vf` and goes to libmpv.
        assert_eq!(meaning("deinterlace", "auto"), Meaning::Deinterlace(true));
        assert_eq!(meaning("deinterlace", "no"), Meaning::Deinterlace(false));
    }

    #[test]
    fn commands_map_to_avplayer_or_libmpv() {
        assert_eq!(
            action(&["seek", "12.5", "absolute+exact"]),
            Action::Seek {
                target: Target::Absolute(12.5),
                exact: true
            }
        );
        assert_eq!(
            action(&["seek", "-10", "relative"]),
            Action::Seek {
                target: Target::Relative(-10.),
                exact: true
            }
        );
        assert_eq!(
            action(&["seek", "30", "absolute+keyframes"]),
            Action::Seek {
                target: Target::Absolute(30.),
                exact: false
            }
        );
        assert_eq!(action(&["cycle", "pause"]), Action::TogglePause);
        assert_eq!(action(&["frame-back-step"]), Action::Step(-1));
        assert_eq!(action(&["sub-add", "/tmp/a.srt"]), Action::NeedsLibmpv);
        assert_eq!(action(&["osd-overlay", "7", "none", ""]), Action::Ignore);
        assert_eq!(
            action(&["osd-overlay", "7", "ass-events", "x"]),
            Action::NeedsLibmpv
        );
        assert_eq!(action(&["add", "audio-delay", "0.1"]), Action::NeedsLibmpv);
        assert!(matches!(
            action(&["screenshot-to-file", "/tmp/a.png", "video"]),
            Action::Screenshot(_)
        ));
    }

    #[test]
    fn codecs_are_named() {
        assert_eq!(codec_name(u32::from_be_bytes(*b"avc1")), "h264");
        assert_eq!(codec_name(u32::from_be_bytes(*b"hvc1")), "hevc");
        assert_eq!(codec_name(u32::from_be_bytes(*b"aac ")), "aac");
    }

    #[test]
    fn audio_tracks_switch_as_renditions_or_go_to_libmpv() {
        // Tracks 1 and 3 are renditions; track 2 (an AC-3 core, say) is
        // not, and track 3 plays.
        let renditions = [1, 3];
        assert_eq!(
            audio_switch("1", Some(3), &renditions),
            AudioSwitch::Rendition(0)
        );
        assert_eq!(
            audio_switch(" 3 ", Some(1), &renditions),
            AudioSwitch::Rendition(1)
        );
        assert_eq!(audio_switch("3", Some(3), &renditions), AudioSwitch::Stay);
        assert_eq!(
            audio_switch("auto", Some(3), &renditions),
            AudioSwitch::Stay
        );
        assert_eq!(
            audio_switch("2", Some(3), &renditions),
            AudioSwitch::Handover
        );
        assert_eq!(
            audio_switch("no", Some(3), &renditions),
            AudioSwitch::Handover
        );
        assert_eq!(
            audio_switch("9", Some(3), &renditions),
            AudioSwitch::Handover
        );
        // One track muxed with the video: no renditions.
        assert_eq!(audio_switch("1", Some(1), &[]), AudioSwitch::Stay);
        assert_eq!(audio_switch("2", Some(1), &[]), AudioSwitch::Handover);
        let track = |kind: &str, id: i64, selected: bool| crate::playback::Track {
            id,
            kind: kind.into(),
            selected,
            ..Default::default()
        };
        let mut tracks = vec![
            track("video", 1, true),
            track("audio", 1, true),
            track("audio", 2, false),
            track("audio", 3, false),
            track("sub", 1, true),
        ];
        select_track(&mut tracks, "audio", 3);
        assert_eq!(
            tracks
                .iter()
                .map(|t| (t.kind.as_str(), t.id, t.selected))
                .collect::<Vec<_>>(),
            [
                ("video", 1, true),
                ("audio", 1, false),
                ("audio", 2, false),
                ("audio", 3, true),
                ("sub", 1, true),
            ]
        );
    }
}
