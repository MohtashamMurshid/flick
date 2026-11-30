//! Player preferences from Settings › Player and Advanced: seeking, volume,
//! the audio equalizer, screenshots, the controls' layout, the queue, and
//! extra mpv options and filters. Each becomes mpv properties; nothing here
//! talks to libmpv directly.

use crate::i18n::{tr, trf};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Seek steps offered for the arrow keys, in seconds.
pub const SEEK_STEPS: [u32; 4] = [5, 10, 15, 30];
/// Highest volumes offered, in percent; mpv's `volume-max`.
pub const MAX_VOLUMES: [u32; 3] = [100, 150, 200];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReplayGain {
    #[default]
    Off,
    Track,
    Album,
}

impl ReplayGain {
    pub fn mpv(self) -> &'static str {
        match self {
            Self::Off => "no",
            Self::Track => "track",
            Self::Album => "album",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenshotFormat {
    #[default]
    Png,
    Jpeg,
}

impl ScreenshotFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// Which player controls to show, independent of the interface style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlsChoice {
    /// The interface style's own controls.
    #[default]
    Style,
    /// A floating panel, as on macOS.
    Floating,
    /// A bar along the bottom, as on Windows.
    Bar,
    /// One compact row, as on GNOME.
    Compact,
}

/// How the two stereo channels reach the speakers, as in VLC's Stereo
/// audio mode, plus its karaoke (vocal remover) effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StereoMode {
    #[default]
    Stereo,
    Mono,
    Left,
    Right,
    Reverse,
    /// The center, where vocals usually are, removed.
    Karaoke,
}

impl StereoMode {
    pub const ALL: [Self; 6] = [
        Self::Stereo,
        Self::Mono,
        Self::Left,
        Self::Right,
        Self::Reverse,
        Self::Karaoke,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stereo => tr("Stereo"),
            Self::Mono => tr("Mono"),
            Self::Left => tr("Left"),
            Self::Right => tr("Right"),
            Self::Reverse => tr("Reverse"),
            Self::Karaoke => tr("Karaoke"),
        }
    }

    /// FFmpeg's `pan`, wrapped in `lavfi=[…]` because libmpv's own filter
    /// syntax can't carry its `|` separators.
    fn filter(self) -> Option<&'static str> {
        match self {
            Self::Stereo => None,
            Self::Mono => Some("lavfi=[pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1]"),
            Self::Left => Some("lavfi=[pan=stereo|c0=c0|c1=c0]"),
            Self::Right => Some("lavfi=[pan=stereo|c0=c1|c1=c1]"),
            Self::Reverse => Some("lavfi=[pan=stereo|c0=c1|c1=c0]"),
            Self::Karaoke => Some("lavfi=[pan=stereo|c0=c0-c1|c1=c1-c0]"),
        }
    }
}

/// Channels sent to the audio device: libmpv's `audio-channels`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Channels {
    /// What the device supports, up to the file's own.
    #[default]
    Auto,
    Stereo,
    Surround51,
    Surround71,
    Mono,
}

impl Channels {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Stereo,
        Self::Surround51,
        Self::Surround71,
        Self::Mono,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => tr("Auto"),
            Self::Stereo => tr("Stereo"),
            Self::Surround51 => "5.1",
            Self::Surround71 => "7.1",
            Self::Mono => tr("Mono"),
        }
    }

    pub fn mpv(self) -> &'static str {
        match self {
            Self::Auto => "auto-safe",
            Self::Stereo => "stereo",
            Self::Surround51 => "5.1",
            Self::Surround71 => "7.1",
            Self::Mono => "mono",
        }
    }
}

/// What a file with sound but no picture shows, as VLC's visualizations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Visualization {
    /// The cover art, if any.
    #[default]
    None,
    Spectrum,
    Waveform,
    Frequencies,
    Scope,
    Meter,
    /// Glowing Lissajous trails that fade slowly, in the spirit of VLC's
    /// Goom.
    Trails,
    Histogram,
    /// Where each sound sits between the speakers.
    Field,
}

impl Visualization {
    pub const ALL: [Self; 9] = [
        Self::None,
        Self::Spectrum,
        Self::Waveform,
        Self::Frequencies,
        Self::Scope,
        Self::Meter,
        Self::Trails,
        Self::Histogram,
        Self::Field,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => tr("Cover art"),
            Self::Spectrum => tr("Spectrum"),
            Self::Waveform => tr("Waveform"),
            Self::Frequencies => tr("Frequencies"),
            Self::Scope => tr("Vectorscope"),
            Self::Meter => tr("Meter"),
            Self::Trails => tr("Trails"),
            Self::Histogram => tr("Histogram"),
            Self::Field => tr("Stereo field"),
        }
    }

    /// libmpv's `lavfi-complex` for this visualization: the first audio
    /// track split between the speakers and an FFmpeg visualizer. Those
    /// that draw with transparency are flattened onto black, which libmpv
    /// would otherwise show over a checkerboard.
    pub fn graph(self) -> Option<String> {
        let visualizer = match self {
            Self::None => return None,
            Self::Spectrum => {
                "showspectrum=s=1280x720:slide=scroll:mode=combined:color=intensity:scale=log"
            }
            Self::Waveform => {
                "showwaves=s=1280x720:mode=cline:rate=30:colors=0x4a9eff|0xff6b9e,format=gbrp"
            }
            Self::Frequencies => "showcqt=s=1280x720:fps=30:bar_g=2:sono_g=4",
            Self::Scope => "avectorscope=s=720x720:zoom=1.5:draw=line:rate=30,format=gbrp",
            Self::Meter => "showvolume=w=1200:h=80:f=0.9:r=30,format=gbrp",
            Self::Trails => {
                "avectorscope=s=1280x720:mode=lissajous:draw=line:scale=sqrt:zoom=2:rate=30\
                 :rc=110:gc=35:bc=150:rf=0:gf=0:bf=0,format=gbrp,\
                 lagfun=decay=0.92,gblur=sigma=2"
            }
            Self::Histogram => {
                "ahistogram=s=1280x720:r=30:dmode=single:scale=log:ascale=log:rheight=0.5,format=gbrp"
            }
            Self::Field => "showspatial=s=1280x720:r=30",
        };
        Some(format!("[aid1] asplit [ao] [viz]; [viz] {visualizer} [vo]"))
    }
}

/// Where an overlay sits on the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl Corner {
    pub const ALL: [Self; 5] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
        Self::Center,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => tr("Top left"),
            Self::TopRight => tr("Top right"),
            Self::BottomLeft => tr("Bottom left"),
            Self::BottomRight => tr("Bottom right"),
            Self::Center => tr("Center"),
        }
    }
}

/// Equalizer band centers in Hz, an octave apart.
pub const EQ_BANDS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// Band gain limits and step, in dB.
pub const EQ_LIMIT: i32 = 12;
pub const EQ_STEP: i32 = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioEffects {
    pub equalizer: [i32; EQ_BANDS.len()],
    pub preamp: i32,
    pub stereo: StereoMode,
}

impl AudioEffects {
    pub fn is_flat(self) -> bool {
        self == Self::default()
    }

    /// Leave headroom for the largest EQ boost, as in mpv's filter chain.
    pub fn level_db(self) -> i32 {
        self.preamp - self.equalizer.into_iter().fold(0, i32::max)
    }
}

/// Built-in equalizer settings, by name.
pub const EQ_PRESETS: [(&str, [i32; 10]); 7] = [
    ("Flat", [0; 10]),
    ("Bass Boost", [6, 6, 4, 2, 0, 0, 0, 0, 0, 0]),
    ("Treble Boost", [0, 0, 0, 0, 0, 0, 2, 4, 6, 6]),
    ("Voice", [-4, -2, 0, 2, 4, 4, 4, 2, 0, -2]),
    ("Loudness", [6, 4, 0, 0, -2, 0, -2, 0, 4, 2]),
    ("Rock", [4, 4, 2, 0, -2, -2, 0, 2, 4, 4]),
    ("Classical", [4, 2, 2, 0, 0, 0, -2, -2, -2, -4]),
];

pub fn eq_preset_label(name: &str) -> &str {
    match name {
        "Flat" => tr("Flat"),
        "Bass Boost" => tr("Bass Boost"),
        "Treble Boost" => tr("Treble Boost"),
        "Voice" => tr("Voice"),
        "Loudness" => tr("Loudness"),
        "Rock" => tr("Rock"),
        "Classical" => tr("Classical"),
        _ => name,
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct PlayerPreferences {
    /// Seconds the arrow keys and the back and forward buttons move.
    pub seek_step: u32,
    /// Seek to the exact frame; otherwise to the nearest keyframe, which is
    /// faster on files with few keyframes.
    pub exact_seek: bool,
    /// mpv's `volume-max`: 100 keeps the volume at or below the file's level.
    pub max_volume: u32,
    pub replaygain: ReplayGain,
    /// macOS: mpv's AVFoundation audio output, which supports Spatial Audio.
    pub spatial_audio: bool,
    /// Gains in dB for [`EQ_BANDS`].
    pub equalizer: [i32; 10],
    pub screenshot_format: ScreenshotFormat,
    /// Draw subtitles into screenshots.
    pub screenshot_subtitles: bool,
    /// Where screenshots go; None is Pictures/Flick.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_folder: Option<PathBuf>,
    /// Show a screenshot button in the player controls.
    pub screenshot_button: bool,
    pub controls: ControlsChoice,
    /// Keep the window above others while a video plays, as IINA can.
    pub float_while_playing: bool,
    /// Queue the other videos in a video's folder, as IINA's playlist does.
    pub queue_folder: bool,
    /// libmpv's high-quality GPU scalers. Off, the picture is scaled in one
    /// bilinear pass, as other players do, which costs a fraction of the
    /// GPU time and about half the CPU time per frame.
    pub high_quality_video: bool,
    /// Level before the equalizer, in dB, as VLC's preamp.
    pub eq_preamp: i32,
    /// Equalizer settings saved by name, beside [`EQ_PRESETS`].
    pub eq_presets: std::collections::BTreeMap<String, [i32; 10]>,
    /// Evens out loud and quiet passages: FFmpeg's `acompressor`.
    pub compressor: bool,
    /// Keeps the level steady across scenes and files: `dynaudnorm`.
    pub normalize: bool,
    /// Widens the stereo image: `extrastereo`.
    pub stereo_widen: bool,
    /// Blends the channels a little, as speakers do, for headphones:
    /// `crossfeed`, VLC's headphone virtualization.
    pub headphones: bool,
    /// Adds the echo of a room, VLC's spatializer: `aecho`.
    pub spatializer: bool,
    pub stereo_mode: StereoMode,
    pub channels: Channels,
    /// Send AC-3, E-AC-3, DTS, DTS-HD, and TrueHD to the receiver as they
    /// are (S/PDIF or HDMI passthrough).
    pub passthrough: bool,
    /// Semitones up (positive) or down, within an octave.
    pub pitch: i32,
    /// Keep the pitch when the speed changes.
    pub pitch_correction: bool,
    pub visualization: Visualization,
    /// Run mpv's Lua and JavaScript scripts from the scripts folder.
    pub scripts: bool,
    /// Where scripts are; None is `scripts` in Flick's data folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scripts_folder: Option<PathBuf>,
    /// Open mpv's JSON IPC socket for other programs.
    pub ipc: bool,
    /// Play videos AVFoundation plays as they are through it, at a fraction
    /// of libmpv's power; see `av_engine`. macOS only.
    pub system_player: bool,
    /// Control playback from any app with Control-Option-Command keys; see
    /// `global_keys`. macOS only.
    pub global_keys: bool,
    /// Text over every video, as VLC's Marquee, with `$t` for the title,
    /// `$T` the time, `$D` the duration, and `$H` the clock.
    pub marquee: String,
    pub marquee_corner: Corner,
    /// An image over every video, as VLC's Logo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<PathBuf>,
    pub logo_corner: Corner,
    /// The logo's opacity in percent.
    pub logo_opacity: u32,
    /// Added to mpv's `vf` after Flick's own picture adjustments.
    pub video_filters: String,
    /// Added to mpv's `af` after the equalizer.
    pub audio_filters: String,
    /// More mpv options as `name=value`, separated by semicolons or lines;
    /// a value in double quotes may contain semicolons.
    pub mpv_options: String,
}

impl Default for PlayerPreferences {
    fn default() -> Self {
        Self {
            seek_step: 10,
            exact_seek: true,
            max_volume: 100,
            replaygain: ReplayGain::Off,
            spatial_audio: false,
            equalizer: [0; 10],
            screenshot_format: ScreenshotFormat::Png,
            screenshot_subtitles: true,
            screenshot_folder: None,
            screenshot_button: true,
            controls: ControlsChoice::Style,
            float_while_playing: false,
            queue_folder: true,
            high_quality_video: false,
            eq_preamp: 0,
            eq_presets: Default::default(),
            compressor: false,
            normalize: false,
            stereo_widen: false,
            headphones: false,
            spatializer: false,
            stereo_mode: StereoMode::Stereo,
            channels: Channels::Auto,
            passthrough: false,
            pitch: 0,
            pitch_correction: true,
            visualization: Visualization::None,
            scripts: false,
            scripts_folder: None,
            ipc: false,
            system_player: true,
            global_keys: false,
            marquee: String::new(),
            marquee_corner: Corner::TopLeft,
            logo: None,
            logo_corner: Corner::TopRight,
            logo_opacity: 80,
            video_filters: String::new(),
            audio_filters: String::new(),
            mpv_options: String::new(),
        }
    }
}

impl PlayerPreferences {
    /// Keeps hand-edited values within what the interface offers.
    pub fn sanitize(&mut self) {
        if !SEEK_STEPS.contains(&self.seek_step) {
            self.seek_step = 10;
        }
        // The nearest choice Settings offers.
        self.max_volume = MAX_VOLUMES
            .into_iter()
            .min_by_key(|choice| choice.abs_diff(self.max_volume))
            .unwrap_or(100);
        for gain in &mut self.equalizer {
            *gain = (*gain).clamp(-EQ_LIMIT, EQ_LIMIT);
        }
        self.eq_preamp = self.eq_preamp.clamp(-EQ_LIMIT, EQ_LIMIT);
        self.pitch = self.pitch.clamp(-12, 12);
        self.logo_opacity = self.logo_opacity.clamp(10, 100);
        for gains in self.eq_presets.values_mut() {
            for gain in gains {
                *gain = (*gain).clamp(-EQ_LIMIT, EQ_LIMIT);
            }
        }
    }

    /// The seek flags for the arrow keys.
    pub fn seek_flags(&self) -> &'static str {
        if self.exact_seek {
            "absolute+exact"
        } else {
            "absolute+keyframes"
        }
    }

    /// The named preset these gains match, if any: built in, then saved.
    pub fn equalizer_preset(&self) -> Option<&str> {
        EQ_PRESETS
            .iter()
            .find(|(_, gains)| *gains == self.equalizer)
            .map(|(name, _)| *name)
            .or_else(|| {
                self.eq_presets
                    .iter()
                    .find(|(_, gains)| **gains == self.equalizer)
                    .map(|(name, _)| name.as_str())
            })
    }

    /// Saves the current gains under `name`, replacing a saved preset of
    /// that name. Built-in names and blank names are refused.
    pub fn save_equalizer_preset(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(tr("Name the preset.").into());
        }
        if EQ_PRESETS
            .iter()
            .any(|(builtin, _)| builtin.eq_ignore_ascii_case(name))
        {
            return Err(trf(
                "{0} is a built-in preset. Choose another name.",
                &[&name],
            ));
        }
        self.eq_presets.insert(name.to_owned(), self.equalizer);
        Ok(())
    }

    /// libmpv's `pitch`: a factor of 2 per octave.
    pub fn pitch_factor(&self) -> f64 {
        2f64.powf(f64::from(self.pitch) / 12.)
    }

    /// Whether any audio effect beyond the equalizer is on.
    pub fn audio_effects_on(&self) -> bool {
        self.compressor
            || self.normalize
            || self.stereo_widen
            || self.headphones
            || self.spatializer
            || self.stereo_mode != StereoMode::Stereo
            || self.eq_preamp != 0
            || self.pitch != 0
    }

    /// Moves one band by `steps` of [`EQ_STEP`], within ±[`EQ_LIMIT`].
    pub fn step_band(&mut self, band: usize, steps: i32) {
        if let Some(gain) = self.equalizer.get_mut(band) {
            *gain = (*gain + steps * EQ_STEP).clamp(-EQ_LIMIT, EQ_LIMIT);
        }
    }

    fn audio_effects(&self) -> AudioEffects {
        AudioEffects {
            equalizer: self.equalizer,
            preamp: self.eq_preamp,
            stereo: self.stereo_mode,
        }
    }

    /// The settings that a file-based AVPlayer audio mix can reproduce.
    pub fn native_audio_effects(&self) -> Option<AudioEffects> {
        (!self.compressor
            && !self.normalize
            && !self.stereo_widen
            && !self.headphones
            && !self.spatializer
            && !self.passthrough
            && self.channels == Channels::Auto
            && self.pitch == 0
            && self.audio_filters.trim().is_empty())
        .then(|| self.audio_effects())
    }

    /// mpv's `af`: one FFmpeg `equalizer` per band that is not flat, then the
    /// user's own filters. Boosted bands lower the overall level by the
    /// largest boost, so the equalizer cannot clip.
    pub fn audio_filter_chain(&self) -> String {
        let mut filters = Vec::new();
        let level = self.audio_effects().level_db();
        if level != 0 {
            filters.push(format!("volume={level}dB"));
        }
        for (frequency, gain) in EQ_BANDS.iter().zip(self.equalizer) {
            if gain != 0 {
                filters.push(format!("equalizer=f={frequency}:t=o:w=1:g={gain}"));
            }
        }
        if self.compressor {
            filters
                .push("acompressor=threshold=-20dB:ratio=4:attack=20:release=250:makeup=2".into());
        }
        if self.normalize {
            filters.push("dynaudnorm=f=250:g=15:p=0.9".into());
        }
        if let Some(filter) = self.stereo_mode.filter() {
            filters.push(filter.into());
        }
        if self.stereo_widen {
            filters.push("extrastereo=m=1.8".into());
        }
        if self.headphones {
            filters.push("crossfeed=strength=0.3".into());
        }
        if self.spatializer {
            filters.push("aecho=0.8:0.6:45:0.25".into());
        }
        let custom = self.audio_filters.trim();
        if !custom.is_empty() {
            filters.push(custom.to_owned());
        }
        filters.join(",")
    }

    /// Flick's picture filters followed by the user's own.
    pub fn video_filter_chain(&self, picture: &str) -> String {
        [picture, self.video_filters.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// mpv properties for these preferences, applied at startup and when
    /// they change. The filter chains are sent separately.
    pub fn properties(&self) -> Vec<(&'static str, String)> {
        let mut properties = vec![
            ("volume-max", self.max_volume.to_string()),
            ("replaygain", self.replaygain.mpv().to_owned()),
            ("audio-channels", self.channels.mpv().to_owned()),
            (
                "audio-spdif",
                if self.passthrough {
                    "ac3,eac3,dts,dts-hd,truehd"
                } else {
                    ""
                }
                .to_owned(),
            ),
            ("pitch", format!("{:.6}", self.pitch_factor())),
            (
                "audio-pitch-correction",
                if self.pitch_correction { "yes" } else { "no" }.to_owned(),
            ),
        ];
        properties.extend(
            self.scaling()
                .iter()
                .map(|(name, value)| (*name, (*value).to_owned())),
        );
        properties
    }

    /// libmpv's GPU scaling: its own defaults for high quality, else one
    /// bilinear pass without linear-light or sigmoid passes. Measured on a
    /// 4K60 H.264 file shown at 1920×965 on an M6 Mac mini, the efficient
    /// setting took GPU use from 45% to 10% and the player's CPU from 26%
    /// to 15% of a core (docs/VALIDATION.md). The software renderer ignores
    /// these.
    pub fn scaling(&self) -> &'static [(&'static str, &'static str)] {
        if self.high_quality_video {
            &[
                ("scale", "lanczos"),
                ("dscale", "hermite"),
                ("cscale", ""),
                ("correct-downscaling", "yes"),
                ("linear-downscaling", "yes"),
                ("sigmoid-upscaling", "yes"),
                ("hdr-compute-peak", "auto"),
            ]
        } else {
            &[
                ("scale", "bilinear"),
                ("dscale", "bilinear"),
                ("cscale", "bilinear"),
                ("correct-downscaling", "no"),
                ("linear-downscaling", "no"),
                ("sigmoid-upscaling", "no"),
                ("hdr-compute-peak", "no"),
            ]
        }
    }

    /// mpv's `ao` for Spatial Audio on macOS, falling back to Core Audio
    /// where this libmpv lacks AVFoundation output. None leaves mpv's own
    /// choice, or `FLICK_AUDIO=null`, alone.
    pub fn audio_output(&self) -> Option<&'static str> {
        (cfg!(target_os = "macos") && self.spatial_audio).then_some("avfoundation,coreaudio")
    }

    /// The extra mpv options as `(name, value)` pairs. An entry with no `=`
    /// turns a flag on; blank entries and `#` comments are skipped. Entries
    /// whose name is not a plain option name are returned as errors.
    pub fn extra_options(&self) -> (Vec<(String, String)>, Vec<String>) {
        let mut options = Vec::new();
        let mut errors = Vec::new();
        for line in split_options(&self.mpv_options) {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.strip_prefix("--").unwrap_or(line);
            let (name, value) = line.split_once('=').unwrap_or((line, "yes"));
            let name = name.trim();
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or(value);
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '/' | '_'))
            {
                errors.push(line.to_owned());
            } else {
                options.push((name.to_owned(), value.to_owned()));
            }
        }
        (options, errors)
    }
}

/// Splits at line breaks, and at semicolons outside double quotes and
/// brackets, so `af=lavfi=[a;b]` and `sub-file-paths="a;b"` stay whole.
fn split_options(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut depth, mut quoted) = (0, 0usize, false);
    for (index, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => depth = depth.saturating_sub(1),
            '\n' => {
                parts.push(&text[start..index]);
                start = index + 1;
                (depth, quoted) = (0, false);
            }
            ';' if !quoted && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_flicks_earlier_behavior() {
        let preferences = PlayerPreferences::default();
        assert_eq!(preferences.seek_flags(), "absolute+exact");
        assert_eq!(preferences.audio_filter_chain(), "");
        assert_eq!(preferences.video_filter_chain(""), "");
        assert_eq!(preferences.equalizer_preset(), Some("Flat"));
        assert!(preferences.screenshot_button);
        let json = serde_json::to_string(&preferences).unwrap();
        let loaded: PlayerPreferences = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, preferences);
        // Settings saved before these existed load as defaults.
        let old: PlayerPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(old, preferences);
        let hidden: PlayerPreferences =
            serde_json::from_str(r#"{"screenshot_button":false}"#).unwrap();
        assert!(!hidden.screenshot_button);
    }

    #[test]
    fn hand_edited_values_are_brought_into_range() {
        let mut preferences: PlayerPreferences = serde_json::from_str(
            r#"{"seek_step":7,"max_volume":900,"equalizer":[40,0,0,0,0,0,0,0,0,-40]}"#,
        )
        .unwrap();
        preferences.sanitize();
        assert_eq!(preferences.seek_step, 10);
        assert_eq!(preferences.max_volume, 200);
        let mut between: PlayerPreferences = serde_json::from_str(r#"{"max_volume":120}"#).unwrap();
        between.sanitize();
        assert_eq!(between.max_volume, 100);
        assert_eq!(preferences.equalizer[0], EQ_LIMIT);
        assert_eq!(preferences.equalizer[9], -EQ_LIMIT);
    }

    #[test]
    fn the_equalizer_leaves_flat_bands_out_and_makes_room_for_boosts() {
        let mut preferences = PlayerPreferences::default();
        preferences.step_band(0, 3);
        preferences.step_band(9, -1);
        preferences.step_band(42, 1);
        preferences.audio_filters = " loudnorm ".into();
        assert_eq!(
            preferences.audio_filter_chain(),
            "volume=-6dB,equalizer=f=31:t=o:w=1:g=6,equalizer=f=16000:t=o:w=1:g=-2,loudnorm"
        );
        preferences.step_band(0, 10);
        assert_eq!(preferences.equalizer[0], EQ_LIMIT);
        preferences.equalizer = EQ_PRESETS[1].1;
        assert_eq!(preferences.equalizer_preset(), Some("Bass Boost"));
    }

    #[test]
    fn video_filters_follow_the_picture_adjustments() {
        let mut preferences = PlayerPreferences::default();
        assert_eq!(preferences.video_filter_chain("hflip"), "hflip");
        preferences.video_filters = "gradfun".into();
        assert_eq!(preferences.video_filter_chain("hflip"), "hflip,gradfun");
        assert_eq!(preferences.video_filter_chain(""), "gradfun");
    }

    #[test]
    fn extra_options_parse_one_a_line() {
        let preferences = PlayerPreferences {
            mpv_options: "# comment\n--sub-font=Avenir Next;\ninterpolation; bad name=1;=x\n"
                .into(),
            ..Default::default()
        };
        let (options, errors) = preferences.extra_options();
        assert_eq!(
            options,
            [
                ("sub-font".to_owned(), "Avenir Next".to_owned()),
                ("interpolation".to_owned(), "yes".to_owned()),
            ]
        );
        assert_eq!(errors, ["bad name=1", "=x"]);
        let quoted = PlayerPreferences {
            mpv_options: r#"sub-file-paths="subs;Subs"; af=lavfi=[aformat=s16;anull]; pause"#
                .into(),
            ..Default::default()
        };
        assert_eq!(
            quoted.extra_options().0,
            [
                ("sub-file-paths".to_owned(), "subs;Subs".to_owned()),
                ("af".to_owned(), "lavfi=[aformat=s16;anull]".to_owned()),
                ("pause".to_owned(), "yes".to_owned()),
            ]
        );
    }
}
