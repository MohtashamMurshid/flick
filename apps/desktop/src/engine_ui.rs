//! Chooses AVFoundation for supported local files, including MKV over
//! loopback HLS, and hands playback to libmpv for features it provides.

use super::*;
use std::path::Path;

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
        // the layer and compositor can draw stay on AVFoundation.
        let adjusted = reopened && self.video_adjust.layer_filters().is_none();
        let speed = self.store.data.speed;
        let volume = self.store.data.volume;
        preferences.system_player
            && std::env::var("FLICK_ENGINE").as_deref() != Ok("mpv")
            && self.native_video.is_some()
            && self.force_libmpv.as_deref() != Some(path)
            && !flick_tags::is_audio(path)
            && !adjusted
            && self.recording.is_none()
            && !self.cast_holds_player()
            && preferences.native_audio_effects().is_some_and(|effects| {
                (volume <= 100. && effects.is_flat()) || !crate::av_engine::uses_hls(path)
            })
            && (0.25..=4.).contains(&speed)
            && preferences.video_filters.trim().is_empty()
            && preferences.mpv_options.trim().is_empty()
            && !preferences.scripts
            && !preferences.ipc
            && preferences.marquee.trim().is_empty()
            && preferences.logo.is_none()
            && matches!(
                self.store.data.appearance.subtitles.encoding.as_str(),
                "" | "auto" | "utf-8" | "UTF-8"
            )
            && crate::subtitles::sidecars(path)
                .first()
                .is_none_or(|file| file.format.is_some())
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
        } else if !self.native_picture
            && player.native_picture_shown()
            && (self.pip.is_some() || self.view == View::Player)
        {
            // Leaving the player for the library clears its picture, but
            // AVPlayer's stays on the layer: show it again when playback
            // resumed from the library returns to the player or opens in
            // picture in picture.
            self.native_picture = true;
            self.sync_native_video();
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
