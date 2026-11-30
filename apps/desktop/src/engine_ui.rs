//! Chooses AVFoundation for supported local files, including MKV over
//! loopback HLS, and hands playback to libmpv for features it provides.

use super::*;
use crate::player_prefs::{Channels, StereoMode};
use std::path::Path;

/// Subtitle files libmpv would load beside a video.
const SUBTITLES: [&str; 8] = ["srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "smi"];

/// Whether a subtitle file, or a Subs folder, sits beside `path`, which
/// libmpv would load with the video.
pub fn has_sidecar_subtitles(path: &Path) -> bool {
    let (Some(folder), Some(stem)) = (path.parent(), path.file_stem()) else {
        return false;
    };
    let stem = stem.to_string_lossy().to_lowercase();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let candidate = Path::new(&name);
        let subtitle = candidate
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| SUBTITLES.contains(&extension));
        (subtitle && name.starts_with(&stem))
            || (matches!(name.as_str(), "subs" | "subtitles")
                && entry.file_type().is_ok_and(|kind| kind.is_dir()))
    })
}

impl Flick {
    /// Whether to play `path` through AVFoundation: on, nothing set that
    /// only libmpv does, and a file AVFoundation plays as Flick needs.
    pub(super) fn plays_natively(&self, path: &Path) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        let preferences = &self.store.data.player;
        let reopened = self
            .source()
            .is_some_and(|playing| same_video(playing, &Source::Local(path.to_owned())));
        // A new video starts without the last one's adjustments. Those
        // Core Image can draw stay on AVFoundation.
        let adjusted = reopened
            && self.video_adjust != Default::default()
            && self.video_adjust.layer_filters().is_none();
        let speed = self.store.data.speed;
        preferences.system_player
            && std::env::var("FLICK_ENGINE").as_deref() != Ok("mpv")
            && self.native_video.is_some()
            && self.force_libmpv.as_deref() != Some(path)
            && !flick_tags::is_audio(path)
            && !adjusted
            && self.recording.is_none()
            && !self.cast_holds_player()
            && self.store.data.volume <= 100.
            && (0.25..=4.).contains(&speed)
            && preferences.video_filters.trim().is_empty()
            && preferences.audio_filters.trim().is_empty()
            && preferences.mpv_options.trim().is_empty()
            && !preferences.scripts
            && !preferences.ipc
            && preferences.marquee.trim().is_empty()
            && preferences.logo.is_none()
            && preferences.equalizer == [0; 10]
            && preferences.eq_preamp == 0
            && !(preferences.compressor
                || preferences.normalize
                || preferences.stereo_widen
                || preferences.headphones
                || preferences.spatializer
                || preferences.passthrough)
            && preferences.stereo_mode == StereoMode::Stereo
            && preferences.channels == Channels::Auto
            && preferences.pitch == 0
            && !has_sidecar_subtitles(path)
            && !(crate::teletext::is_recording(path)
                && crate::teletext::has_broadcast_subtitles(path))
            && player.native_can_play(path)
    }

    /// Follows AVFoundation: its first picture, and handing playback to
    /// libmpv when something only libmpv does is asked for.
    pub(super) fn follow_native_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = &self.player else {
            return;
        };
        if player.take_native_picture() {
            self.native_picture = true;
            self.sync_native_video();
            if self.open_state != player_ui::OpenState::Shown
                && let Some(error) = self.open_state.shown()
            {
                self.error = Some(error);
            }
            if let Some(started) = self.opened_at.take() {
                tracing::info!(
                    elapsed_ms = started.elapsed().as_millis(),
                    engine = "AVFoundation",
                    "First video presentation submitted"
                );
            }
            cx.notify();
        }
        let Some(player) = &self.player else {
            return;
        };
        let Some(fallback) = player.take_native_fallback() else {
            return;
        };
        let Some(Source::Local(path)) = self.source().cloned() else {
            return;
        };
        tracing::info!(
            position = fallback.position,
            "Playing on with libmpv for what AVFoundation can't do"
        );
        self.native_picture = false;
        self.force_libmpv = Some(path.clone());
        self.native_resume = Some(fallback);
        let queued = self
            .queue
            .playing()
            .filter(|item| item.path() == Some(path.as_path()))
            .map(|item| item.id);
        self.open_prepared(
            playlist_ui::OpenFile { path, queued },
            true,
            player_ui::Origin::Pointer,
            window,
            cx,
        );
    }

    /// Once libmpv has loaded a video AVFoundation handed over: its pause,
    /// and the commands AVFoundation couldn't run.
    pub(super) fn finish_native_handover(&mut self, cx: &mut Context<Self>) {
        let Some(fallback) = self.native_resume.take() else {
            return;
        };
        for command in &fallback.replay {
            let args: Vec<&str> = command.iter().map(String::as_str).collect();
            self.command(&args, cx);
        }
        if fallback.paused {
            self.property("pause", "yes", cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_beside_a_video_keep_it_on_libmpv() {
        let folder = tempfile::tempdir().unwrap();
        let video = folder.path().join("Film.mp4");
        std::fs::write(&video, b"").unwrap();
        assert!(!has_sidecar_subtitles(&video));
        std::fs::write(folder.path().join("Other.srt"), b"").unwrap();
        assert!(!has_sidecar_subtitles(&video));
        std::fs::write(folder.path().join("Film.en.srt"), b"").unwrap();
        assert!(has_sidecar_subtitles(&video));
        let other = tempfile::tempdir().unwrap();
        let video = other.path().join("Clip.mov");
        std::fs::create_dir(other.path().join("Subs")).unwrap();
        assert!(has_sidecar_subtitles(&video));
    }
}
