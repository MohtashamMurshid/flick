//! Rebindable player shortcuts.
//!
//! Bindings are stored as GPUI-style keystroke strings such as `space`,
//! `shift-l`, or `ctrl-o`. Following GPUI, Shift is kept only for letters
//! and named keys: `?` is stored as `?`, not `shift-/`.

use crate::i18n::{tr, trf};
use gpui::Keystroke;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shortcut {
    PlayPause,
    SeekBack,
    SeekForward,
    VolumeUp,
    VolumeDown,
    Mute,
    Fullscreen,
    PictureInPicture,
    FrameBack,
    FrameForward,
    ShuttleBack,
    ShuttlePause,
    ShuttleForward,
    PreviousChapter,
    NextChapter,
    PreviousEpisode,
    NextEpisode,
    LoopAb,
    AudioDelayDown,
    AudioDelayUp,
    SubtitleDelayDown,
    SubtitleDelayUp,
    LoopFile,
    Screenshot,
    CopyScreenshot,
    CopyText,
    SpeedDown,
    SpeedUp,
    SpeedReset,
    MediaInfo,
    ShowShortcuts,
    JumpBackShort,
    JumpForwardShort,
    JumpBackLong,
    JumpForwardLong,
    JumpBackHuge,
    JumpForwardHuge,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CycleZoom,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    CycleAspect,
    CycleCrop,
    CycleDeinterlace,
    Rotate,
    SubSyncMarkAudio,
    SubSyncMarkSubtitle,
    SubSyncApply,
    SubSyncReset,
    PitchDown,
    PitchUp,
    Record,
    AddBookmark,
}

impl Shortcut {
    /// Every shortcut, in the order the shortcuts page lists them.
    pub const ALL: [Self; 57] = [
        Self::PlayPause,
        Self::SeekBack,
        Self::SeekForward,
        Self::VolumeUp,
        Self::VolumeDown,
        Self::Mute,
        Self::Fullscreen,
        Self::PictureInPicture,
        Self::FrameBack,
        Self::FrameForward,
        Self::ShuttleBack,
        Self::ShuttlePause,
        Self::ShuttleForward,
        Self::PreviousChapter,
        Self::NextChapter,
        Self::PreviousEpisode,
        Self::NextEpisode,
        Self::LoopAb,
        Self::AudioDelayDown,
        Self::AudioDelayUp,
        Self::SubtitleDelayDown,
        Self::SubtitleDelayUp,
        Self::LoopFile,
        Self::Screenshot,
        Self::CopyScreenshot,
        Self::CopyText,
        Self::SpeedDown,
        Self::SpeedUp,
        Self::SpeedReset,
        Self::MediaInfo,
        Self::ShowShortcuts,
        Self::JumpBackShort,
        Self::JumpForwardShort,
        Self::JumpBackLong,
        Self::JumpForwardLong,
        Self::JumpBackHuge,
        Self::JumpForwardHuge,
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
        Self::CycleZoom,
        Self::PanLeft,
        Self::PanRight,
        Self::PanUp,
        Self::PanDown,
        Self::CycleAspect,
        Self::CycleCrop,
        Self::CycleDeinterlace,
        Self::Rotate,
        Self::SubSyncMarkAudio,
        Self::SubSyncMarkSubtitle,
        Self::SubSyncApply,
        Self::SubSyncReset,
        Self::PitchDown,
        Self::PitchUp,
        Self::Record,
        Self::AddBookmark,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => tr("Play / pause"),
            Self::SeekBack => tr("Seek back"),
            Self::SeekForward => tr("Seek forward"),
            Self::VolumeUp => tr("Volume up"),
            Self::VolumeDown => tr("Volume down"),
            Self::Mute => tr("Mute"),
            Self::Fullscreen => tr("Fullscreen"),
            Self::PictureInPicture => tr("Picture in picture"),
            Self::FrameBack => tr("Previous frame"),
            Self::FrameForward => tr("Next frame"),
            Self::ShuttleBack => tr("Slower, or back 10 seconds"),
            Self::ShuttlePause => tr("Pause and normal speed"),
            Self::ShuttleForward => tr("Play, then faster"),
            Self::PreviousChapter => tr("Previous chapter"),
            Self::NextChapter => tr("Next chapter"),
            Self::PreviousEpisode => tr("Previous episode"),
            Self::NextEpisode => tr("Next episode"),
            Self::LoopAb => tr("A–B loop: start, end, clear"),
            Self::AudioDelayDown => tr("Audio earlier by 50 ms"),
            Self::AudioDelayUp => tr("Audio later by 50 ms"),
            Self::SubtitleDelayDown => tr("Subtitles earlier by 100 ms"),
            Self::SubtitleDelayUp => tr("Subtitles later by 100 ms"),
            Self::LoopFile => tr("Repeat this video"),
            Self::Screenshot => tr("Save a screenshot"),
            Self::CopyScreenshot => tr("Copy the frame"),
            Self::CopyText => tr("Copy text in the frame"),
            Self::SpeedDown => tr("Slower"),
            Self::SpeedUp => tr("Faster"),
            Self::SpeedReset => tr("Normal speed"),
            Self::MediaInfo => tr("Media information"),
            Self::ShowShortcuts => tr("Show shortcuts"),
            Self::JumpBackShort => tr("Back 3 seconds"),
            Self::JumpForwardShort => tr("Forward 3 seconds"),
            Self::JumpBackLong => tr("Back 1 minute"),
            Self::JumpForwardLong => tr("Forward 1 minute"),
            Self::JumpBackHuge => tr("Back 5 minutes"),
            Self::JumpForwardHuge => tr("Forward 5 minutes"),
            Self::ZoomIn => tr("Zoom in"),
            Self::ZoomOut => tr("Zoom out"),
            Self::ZoomReset => tr("Fit the whole picture"),
            Self::CycleZoom => tr("Next zoom: fit, fill, 1:2, 1:1, 2:1"),
            Self::PanLeft => tr("Pan left"),
            Self::PanRight => tr("Pan right"),
            Self::PanUp => tr("Pan up"),
            Self::PanDown => tr("Pan down"),
            Self::CycleAspect => tr("Next aspect ratio"),
            Self::CycleCrop => tr("Next crop"),
            Self::CycleDeinterlace => tr("Next deinterlace mode"),
            Self::Rotate => tr("Rotate 90°"),
            Self::SubSyncMarkAudio => tr("Subtitle sync: mark when a line is heard"),
            Self::SubSyncMarkSubtitle => tr("Subtitle sync: mark when it is shown"),
            Self::SubSyncApply => tr("Subtitle sync: line them up"),
            Self::SubSyncReset => tr("Subtitle sync: reset"),
            Self::PitchDown => tr("Pitch down a semitone"),
            Self::PitchUp => tr("Pitch up a semitone"),
            Self::Record => tr("Record the stream, or stop"),
            Self::AddBookmark => tr("Add a bookmark"),
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            Self::PlayPause => "space",
            Self::SeekBack => "left",
            Self::SeekForward => "right",
            Self::VolumeUp => "up",
            Self::VolumeDown => "down",
            Self::Mute => "m",
            Self::Fullscreen => "f",
            Self::PictureInPicture => "p",
            Self::FrameBack => ",",
            Self::FrameForward => ".",
            Self::ShuttleBack => "j",
            Self::ShuttlePause => "k",
            Self::ShuttleForward => "l",
            Self::PreviousChapter => "pageup",
            Self::NextChapter => "pagedown",
            Self::PreviousEpisode => "shift-p",
            Self::NextEpisode => "shift-n",
            Self::LoopAb => "b",
            Self::AudioDelayDown => "[",
            Self::AudioDelayUp => "]",
            Self::SubtitleDelayDown => "z",
            Self::SubtitleDelayUp => "x",
            Self::LoopFile => "shift-l",
            Self::Screenshot => "s",
            Self::CopyScreenshot => "shift-s",
            Self::CopyText => "shift-t",
            Self::SpeedDown => "-",
            Self::SpeedUp => "=",
            Self::SpeedReset => "backspace",
            Self::MediaInfo => "i",
            Self::ShowShortcuts => "?",
            Self::JumpBackShort => "shift-left",
            Self::JumpForwardShort => "shift-right",
            Self::JumpBackLong => "alt-left",
            Self::JumpForwardLong => "alt-right",
            Self::JumpBackHuge => "alt-shift-left",
            Self::JumpForwardHuge => "alt-shift-right",
            Self::ZoomIn => "alt-=",
            Self::ZoomOut => "alt--",
            Self::ZoomReset => "alt-backspace",
            Self::CycleZoom => "shift-z",
            Self::PanLeft => "ctrl-alt-left",
            Self::PanRight => "ctrl-alt-right",
            Self::PanUp => "ctrl-alt-up",
            Self::PanDown => "ctrl-alt-down",
            Self::CycleAspect => "a",
            Self::CycleCrop => "c",
            Self::CycleDeinterlace => "d",
            Self::Rotate => "r",
            Self::SubSyncMarkAudio => "shift-h",
            Self::SubSyncMarkSubtitle => "shift-j",
            Self::SubSyncApply => "shift-k",
            Self::SubSyncReset => "alt-shift-k",
            Self::PitchDown => "alt-[",
            Self::PitchUp => "alt-]",
            Self::Record => "shift-r",
            Self::AddBookmark => "shift-b",
        }
    }
}

/// Shortcuts added after rebindable keys shipped, whose default keys someone
/// may already use for something else.
const ADDED_LATER: [Shortcut; 36] = [
    Shortcut::SubtitleDelayDown,
    Shortcut::SubtitleDelayUp,
    Shortcut::LoopFile,
    Shortcut::Screenshot,
    Shortcut::CopyScreenshot,
    Shortcut::CopyText,
    Shortcut::SpeedDown,
    Shortcut::SpeedUp,
    Shortcut::SpeedReset,
    Shortcut::MediaInfo,
    Shortcut::JumpBackShort,
    Shortcut::JumpForwardShort,
    Shortcut::JumpBackLong,
    Shortcut::JumpForwardLong,
    Shortcut::JumpBackHuge,
    Shortcut::JumpForwardHuge,
    Shortcut::ZoomIn,
    Shortcut::ZoomOut,
    Shortcut::ZoomReset,
    Shortcut::CycleZoom,
    Shortcut::PanLeft,
    Shortcut::PanRight,
    Shortcut::PanUp,
    Shortcut::PanDown,
    Shortcut::CycleAspect,
    Shortcut::CycleCrop,
    Shortcut::CycleDeinterlace,
    Shortcut::Rotate,
    Shortcut::SubSyncMarkAudio,
    Shortcut::SubSyncMarkSubtitle,
    Shortcut::SubSyncApply,
    Shortcut::SubSyncReset,
    Shortcut::PitchDown,
    Shortcut::PitchUp,
    Shortcut::Record,
    Shortcut::AddBookmark,
];

/// Whether Flick handles `binding` itself before looking up shortcuts, so a
/// shortcut bound to it would never run. That covers Tab and Escape with
/// any modifiers, Enter, number keys, and the fixed Ctrl or ⌘ commands:
/// O (open), K (search), comma (settings), L (subtitles), and Q (quit).
fn reserved(binding: &str) -> bool {
    let mut key = binding;
    let mut command = false;
    while let Some((modifier, rest)) = key.split_once('-') {
        match modifier {
            "ctrl" | "cmd" | "super" => command = true,
            "alt" | "shift" => {}
            _ => break,
        }
        key = rest;
    }
    match key {
        "escape" => true,
        "tab" => !command,
        "o" | "k" | "," | "l" | "q" => command,
        _ => binding == "enter" || percent_key(binding).is_some(),
    }
}

/// The user's bindings. Only changes from the defaults are stored, so new
/// shortcuts in later versions get their defaults.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct Bindings(BTreeMap<Shortcut, String>);

impl Bindings {
    pub fn binding(&self, shortcut: Shortcut) -> &str {
        self.0
            .get(&shortcut)
            .map_or(shortcut.default_binding(), String::as_str)
    }

    /// The shortcut bound to a pressed key, if any. An empty binding is unset.
    pub fn lookup(&self, keystroke: &str) -> Option<Shortcut> {
        Shortcut::ALL
            .into_iter()
            .find(|shortcut| !keystroke.is_empty() && self.binding(*shortcut) == keystroke)
    }

    /// Binds `keystroke` to `shortcut`. A shortcut that already used the key
    /// is left unbound rather than silently sharing it; it is returned so the
    /// interface can say so. Number keys and reserved keys are refused.
    pub fn assign(
        &mut self,
        shortcut: Shortcut,
        keystroke: &str,
    ) -> Result<Option<Shortcut>, String> {
        if reserved(keystroke) {
            return Err(trf(
                "{0} is reserved. Choose another key.",
                &[&display(keystroke)],
            ));
        }
        let displaced = self.lookup(keystroke).filter(|other| *other != shortcut);
        if let Some(other) = displaced {
            self.set(other, "");
        }
        self.set(shortcut, keystroke);
        Ok(displaced)
    }

    pub fn reset(&mut self, shortcut: Shortcut) {
        // Restoring a default must not leave two shortcuts on one key.
        if let Some(other) = self
            .lookup(shortcut.default_binding())
            .filter(|other| *other != shortcut)
        {
            self.set(other, "");
        }
        self.0.remove(&shortcut);
    }

    pub fn reset_all(&mut self) {
        self.0.clear();
    }

    pub fn is_default(&self) -> bool {
        self.0.is_empty()
    }

    fn set(&mut self, shortcut: Shortcut, keystroke: &str) {
        if keystroke == shortcut.default_binding() {
            self.0.remove(&shortcut);
        } else {
            self.0.insert(shortcut, keystroke.to_owned());
        }
    }

    /// Unsets duplicated bindings from hand-edited settings. Shortcuts on
    /// their default keys keep them, and a changed binding that collides
    /// loses, except against shortcuts added later: a key the user chose
    /// before a shortcut existed stays theirs, and the new one starts unset.
    pub fn sanitize(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let changed = |shortcut: &Shortcut| self.0.contains_key(shortcut);
        let order: Vec<Shortcut> = Shortcut::ALL
            .into_iter()
            .filter(|s| !changed(s) && !ADDED_LATER.contains(s))
            .chain(Shortcut::ALL.into_iter().filter(|s| changed(s)))
            .chain(
                Shortcut::ALL
                    .into_iter()
                    .filter(|s| !changed(s) && ADDED_LATER.contains(s)),
            )
            .collect();
        for shortcut in order {
            let binding = self.binding(shortcut).to_owned();
            if !binding.is_empty() && (reserved(&binding) || !seen.insert(binding)) {
                self.0.insert(shortcut, String::new());
            }
        }
    }
}

/// Starting keymaps, as IINA offers mpv's and other players' keys. A preset
/// replaces every binding; changes after that are the user's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Flick,
    /// mpv's own keys, which IINA's default keymap follows.
    Mpv,
    /// Keys familiar from VLC.
    Vlc,
    /// Bindings that match no preset.
    Custom,
}

impl Preset {
    fn changes(self) -> &'static [(Shortcut, &'static str)] {
        use Shortcut::*;
        match self {
            Self::Flick | Self::Custom => &[],
            Self::Mpv => &[
                (ShuttleBack, ""),
                (ShuttlePause, ""),
                (ShuttleForward, ""),
                (PreviousEpisode, "<"),
                (NextEpisode, ">"),
                (LoopAb, "l"),
                (AudioDelayDown, "ctrl--"),
                (AudioDelayUp, "ctrl-="),
                (SpeedDown, "["),
                (SpeedUp, "]"),
            ],
            Self::Vlc => &[
                (VolumeUp, "ctrl-up"),
                (VolumeDown, "ctrl-down"),
                (PictureInPicture, ""),
                (FrameBack, ""),
                (FrameForward, "e"),
                (ShuttleBack, ""),
                (ShuttlePause, ""),
                (ShuttleForward, ""),
                (PreviousEpisode, "p"),
                (NextEpisode, "n"),
                (LoopFile, "l"),
                (LoopAb, "shift-l"),
                (AudioDelayDown, "j"),
                (AudioDelayUp, "k"),
                (SubtitleDelayDown, "g"),
                (SubtitleDelayUp, "h"),
                (Screenshot, "shift-s"),
                (CopyScreenshot, ""),
                (SpeedDown, "-"),
                (SpeedUp, "+"),
                (SpeedReset, "="),
                (MediaInfo, "ctrl-i"),
                (CycleZoom, "z"),
                (JumpBackLong, "ctrl-left"),
                (JumpForwardLong, "ctrl-right"),
            ],
        }
    }

    pub fn bindings(self) -> Bindings {
        let mut bindings = Bindings::default();
        for (shortcut, key) in self.changes() {
            bindings.set(*shortcut, key);
        }
        bindings
    }

    /// The preset `bindings` are, or Custom.
    pub fn of(bindings: &Bindings) -> Self {
        [Self::Flick, Self::Mpv, Self::Vlc]
            .into_iter()
            .find(|preset| preset.bindings() == *bindings)
            .unwrap_or(Self::Custom)
    }
}

/// A keystroke in binding form: modifiers then key, joined by `-`.
pub fn normalize(keystroke: &Keystroke) -> String {
    let key = keystroke.key.as_str();
    let modifiers = keystroke.modifiers;
    // Single symbols and digits already reflect Shift, as in GPUI.
    let symbol = key.chars().count() == 1 && key.to_lowercase() == key.to_uppercase();
    let mut parts = Vec::new();
    if modifiers.control {
        parts.push("ctrl");
    }
    if modifiers.alt {
        parts.push("alt");
    }
    if modifiers.platform {
        parts.push(if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "super"
        });
    }
    if modifiers.shift && !symbol {
        parts.push("shift");
    }
    parts.push(key);
    parts.join("-")
}

/// The platform's command key with `key`: `⌘K` on macOS, `Ctrl+K` elsewhere.
pub fn command(key: &str) -> String {
    display(&format!(
        "{}-{key}",
        if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        }
    ))
}

/// A readable form of a binding, such as `Shift+L`, `←`, or `⌘O`.
pub fn display(binding: &str) -> String {
    if binding.is_empty() {
        return tr("Not set").into();
    }
    let mut parts = binding.split('-').collect::<Vec<_>>();
    // A binding of "-" itself splits into empty parts.
    if binding.ends_with("--") || binding == "-" {
        parts.retain(|part| !part.is_empty());
        parts.push("-");
    }
    let key = parts.pop().unwrap_or_default();
    let key = match key {
        "space" => "Space".to_owned(),
        "left" => "←".to_owned(),
        "right" => "→".to_owned(),
        "up" => "↑".to_owned(),
        "down" => "↓".to_owned(),
        "pageup" => "Page Up".to_owned(),
        "pagedown" => "Page Down".to_owned(),
        "home" => "Home".to_owned(),
        "end" => "End".to_owned(),
        "backspace" => "Backspace".to_owned(),
        "delete" => "Delete".to_owned(),
        key if key.chars().count() == 1 => key.to_uppercase(),
        key => {
            let mut chars = key.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    };
    let mut text = String::new();
    for modifier in parts {
        text.push_str(match modifier {
            "cmd" => "⌘",
            "ctrl" => "Ctrl+",
            "alt" if cfg!(target_os = "macos") => "⌥",
            "alt" => "Alt+",
            "super" => "Super+",
            "shift" if cfg!(target_os = "macos") => "⇧",
            "shift" => "Shift+",
            other => other,
        });
    }
    text + &key
}

/// Number keys seek to 0–90 percent of the video.
pub fn percent_key(keystroke: &str) -> Option<f64> {
    let digit = keystroke.parse::<u8>().ok().filter(|digit| *digit <= 9)?;
    Some(f64::from(digit) / 10.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keystroke(text: &str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn defaults_are_unique_and_round_trip() {
        let bindings = Bindings::default();
        let mut seen = std::collections::HashSet::new();
        for shortcut in Shortcut::ALL {
            assert!(seen.insert(bindings.binding(shortcut)), "{shortcut:?}");
            assert!(!reserved(shortcut.default_binding()), "{shortcut:?}");
            assert_eq!(bindings.lookup(shortcut.default_binding()), Some(shortcut));
        }
        let json = serde_json::to_string(&bindings).unwrap();
        assert_eq!(json, "{}");
    }

    #[test]
    fn rebinding_moves_a_key_and_unbinds_the_previous_owner() {
        let mut bindings = Bindings::default();
        assert_eq!(
            bindings.assign(Shortcut::LoopAb, "m"),
            Ok(Some(Shortcut::Mute))
        );
        assert_eq!(bindings.lookup("m"), Some(Shortcut::LoopAb));
        assert_eq!(bindings.binding(Shortcut::Mute), "");
        assert_eq!(bindings.lookup("b"), None);
        // An unset shortcut never matches an empty keystroke.
        assert_eq!(bindings.lookup(""), None);
        let json = serde_json::to_string(&bindings).unwrap();
        let loaded: Bindings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded, bindings);
        // Resetting Loop restores "b"; Mute stays unset until reset too.
        bindings.reset(Shortcut::LoopAb);
        assert_eq!(bindings.lookup("b"), Some(Shortcut::LoopAb));
        bindings.reset(Shortcut::Mute);
        assert_eq!(bindings, Bindings::default());
    }

    #[test]
    fn reserved_and_number_keys_cannot_be_bound() {
        let mut bindings = Bindings::default();
        for key in [
            "tab",
            "alt-tab",
            "shift-tab",
            "escape",
            "shift-escape",
            "enter",
            "5",
            "ctrl-o",
            "cmd-o",
            "ctrl-shift-k",
            "super-,",
            "cmd-l",
            "cmd-q",
            "ctrl-q",
        ] {
            assert!(bindings.assign(Shortcut::Mute, key).is_err(), "{key}");
        }
        for key in [
            "shift-m",
            "ctrl-tab",
            "alt-enter",
            "ctrl-5",
            "ctrl--",
            "-",
            "ctrl-f",
        ] {
            assert!(bindings.assign(Shortcut::Mute, key).is_ok(), "{key}");
            assert_eq!(bindings.lookup(key), Some(Shortcut::Mute));
        }
        // A reserved key in hand-edited settings is unset.
        let mut edited: Bindings = serde_json::from_str(r#"{"mute":"ctrl-o"}"#).unwrap();
        edited.sanitize();
        assert_eq!(edited.binding(Shortcut::Mute), "");
    }

    #[test]
    fn hand_edited_duplicates_are_unset() {
        let mut bindings: Bindings = serde_json::from_str(r#"{"mute":"f"}"#).unwrap();
        bindings.sanitize();
        assert_eq!(bindings.binding(Shortcut::Mute), "");
        assert_eq!(bindings.lookup("f"), Some(Shortcut::Fullscreen));
        assert!(serde_json::from_str::<Bindings>(r#"{"unknown":"x"}"#).is_err());
    }

    #[test]
    fn keys_chosen_before_a_shortcut_existed_stay_the_users() {
        // Mute moved to `s` before Screenshot took it as its default.
        let mut bindings: Bindings = serde_json::from_str(r#"{"mute":"s"}"#).unwrap();
        bindings.sanitize();
        assert_eq!(bindings.lookup("s"), Some(Shortcut::Mute));
        assert_eq!(bindings.binding(Shortcut::Screenshot), "");
        // Shortcuts that were there before keep winning.
        let mut bindings: Bindings = serde_json::from_str(r#"{"mute":"f"}"#).unwrap();
        bindings.sanitize();
        assert_eq!(bindings.lookup("f"), Some(Shortcut::Fullscreen));
    }

    #[test]
    fn keystrokes_normalize_like_gpui() {
        assert_eq!(normalize(&keystroke("space")), "space");
        assert_eq!(normalize(&keystroke("shift-l")), "shift-l");
        assert_eq!(normalize(&keystroke("ctrl-o")), "ctrl-o");
        let mut question = keystroke("?");
        question.modifiers.shift = true;
        assert_eq!(normalize(&question), "?");
        assert_eq!(
            display("shift-l"),
            if cfg!(target_os = "macos") {
                "⇧L"
            } else {
                "Shift+L"
            }
        );
        assert_eq!(display("left"), "←");
        assert_eq!(display("pagedown"), "Page Down");
        assert_eq!(display(""), "Not set");
        assert_eq!(display("-"), "-");
    }

    #[test]
    fn presets_have_one_key_per_action_and_no_reserved_keys() {
        for preset in [Preset::Flick, Preset::Mpv, Preset::Vlc] {
            let bindings = preset.bindings();
            let mut seen = std::collections::HashSet::new();
            for shortcut in Shortcut::ALL {
                let key = bindings.binding(shortcut);
                if key.is_empty() {
                    continue;
                }
                assert!(seen.insert(key.to_owned()), "{preset:?} binds {key} twice");
                assert!(!reserved(key), "{preset:?} binds reserved {key}");
            }
            let mut sanitized = bindings.clone();
            sanitized.sanitize();
            assert_eq!(sanitized, bindings, "{preset:?}");
            assert_eq!(Preset::of(&bindings), preset);
        }
        assert_eq!(Preset::Mpv.bindings().lookup("l"), Some(Shortcut::LoopAb));
        assert_eq!(
            Preset::Vlc.bindings().lookup("n"),
            Some(Shortcut::NextEpisode)
        );
        let mut custom = Preset::Mpv.bindings();
        custom.assign(Shortcut::Mute, "shift-m").unwrap();
        assert_eq!(Preset::of(&custom), Preset::Custom);
    }

    #[test]
    fn number_keys_seek_by_tenths() {
        assert_eq!(percent_key("0"), Some(0.));
        assert_eq!(percent_key("7"), Some(0.7));
        assert_eq!(percent_key("10"), None);
        assert_eq!(percent_key("a"), None);
    }
}
