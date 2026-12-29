//! Player features from VLC's Playback menu: recording what plays, a sleep
//! timer, and bookmarks within a video.
//!
//! - **Record** saves the stream as it plays, with libmpv's `stream-record`:
//!   the packets are copied, not re-encoded, so it costs no CPU and keeps
//!   the quality. It suits live streams most, and works for any source.
//! - **Sleep timer** pauses playback, or quits Flick, after some minutes, at
//!   the end of this video, or at the end of the queue.
//! - **Bookmarks** are named times in a video, kept with the settings.
//! - **Gapless playback**: the next song in the queue waits in libmpv's
//!   own playlist, so its audio output plays straight on from one to the
//!   other, as an album was mastered. VLC 3 closes and reopens its audio
//!   output between files.

use super::*;
use crate::i18n::{tr, trf};

pub use crate::store::Bookmark;

/// When the sleep timer acts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sleep {
    At(Instant),
    EndOfVideo,
    EndOfQueue,
}

/// What the sleep timer does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SleepAction {
    #[default]
    Pause,
    Quit,
}

/// Minutes the sleep timer offers.
pub const SLEEP_MINUTES: [u64; 6] = [15, 30, 45, 60, 90, 120];

/// Where recordings go: `Movies/Flick Recordings`, else beside screenshots.
pub fn recordings_folder() -> Option<PathBuf> {
    let dirs = directories::UserDirs::new()?;
    Some(match dirs.video_dir() {
        Some(movies) => movies.join("Flick Recordings"),
        None => dirs.home_dir().join("Flick Recordings"),
    })
}

/// "1 h 05 min" or "12 min" or "40 s" for a remaining duration.
pub fn remaining(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds >= 3600 {
        format!("{} h {:02} min", seconds / 3600, (seconds % 3600) / 60)
    } else if seconds >= 60 {
        format!("{} min", seconds.div_ceil(60))
    } else {
        trf("{0} s", &[&seconds])
    }
}

fn queue_launch_media(queue: &mut crate::queue::Queue, paths: &[PathBuf]) {
    let mut entries = Vec::new();
    for path in paths {
        match decode_flick_link(path) {
            FlickLink::Stream(url) => {
                if crate::streams::is_queueable_url(&url) {
                    entries.push(flick_core::playlist::Entry::new(
                        flick_core::playlist::Location::Url(url),
                    ));
                }
            }
            FlickLink::Refused => {}
            FlickLink::NotFlick => {
                if let Some(url) = launch_stream_url(path) {
                    if crate::streams::is_queueable_url(&url) {
                        entries.push(flick_core::playlist::Entry::new(
                            flick_core::playlist::Location::Url(url),
                        ));
                    }
                } else if !is_magnet(path)
                    && !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
                    && !path.is_dir()
                {
                    entries.push(flick_core::playlist::Entry::new(
                        flick_core::playlist::Location::File(path.clone()),
                    ));
                }
            }
        }
    }
    queue.queue_batch(entries);
}

impl Flick {
    /// Starts or stops recording the playing stream into a new file.
    pub(super) fn toggle_record(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.recording.take() {
            self.property("stream-record", "", cx);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.show_status(trf("Saved {0} in Flick Recordings", &[&name]));
            return;
        }
        if self.source().is_none() || !self.file_loaded {
            return;
        }
        let Some(folder) = recordings_folder() else {
            self.error = Some(tr("There is no Movies folder to record into.").into());
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&folder) {
            self.error = Some(trf("Could not make {0}. {1}", &[&folder.display(), &error]));
            return;
        }
        let title = self.source().map(Source::title).unwrap_or_default();
        // Matroska holds any codec a stream can carry.
        let path = crate::screenshot::path(&folder, &title, self.snapshot.position, "mkv", |p| {
            p.exists()
        });
        let Some(target) = path.to_str() else {
            self.error = Some(tr("The recording's path is not valid text.").into());
            return;
        };
        self.property("stream-record", target, cx);
        if self.error.is_none() {
            self.recording = Some(path);
            self.show_status(tr("Recording; press again to stop"));
        }
    }

    /// Stops recording, as a new video opens.
    pub(super) fn stop_recording(&mut self) {
        if self.recording.take().is_some()
            && let Some(player) = &self.player
        {
            let _ = player.set_optional_property("stream-record", "");
        }
    }

    pub(super) fn set_sleep(&mut self, sleep: Option<Sleep>) {
        self.sleep = sleep;
        let text = match sleep {
            None => tr("Sleep timer off").to_owned(),
            Some(Sleep::At(at)) => trf(
                "Sleeping in {0}",
                &[&remaining(at.saturating_duration_since(Instant::now()))],
            ),
            Some(Sleep::EndOfVideo) => tr("Sleeping at the end of this video").into(),
            Some(Sleep::EndOfQueue) => tr("Sleeping at the end of the queue").into(),
        };
        self.show_status(text);
    }

    /// Acts on the sleep timer. `ended` is true on the tick the video
    /// reached its end. Returns true when it acted, so the caller doesn't
    /// go on to the next video.
    pub(super) fn follow_sleep_timer(&mut self, ended: bool, cx: &mut Context<Self>) -> bool {
        let due = match self.sleep {
            None => false,
            Some(Sleep::At(at)) => Instant::now() >= at,
            Some(Sleep::EndOfVideo) => ended,
            Some(Sleep::EndOfQueue) => ended && self.queue.next().is_none() && !self.queue.repeat,
        };
        if !due {
            return false;
        }
        self.sleep = None;
        match self.sleep_action {
            SleepAction::Pause => {
                self.up_next = None;
                self.property("pause", "yes", cx);
                self.show_status(tr("Paused by the sleep timer"));
            }
            SleepAction::Quit => {
                self.persist();
                cx.defer(crate::shutdown::request);
            }
        }
        true
    }

    /// Applies the command line's options once the first video loads:
    /// the rest of its media queued, and its start, volume, speed, files,
    /// repeat, fullscreen, picture in picture, and play-and-exit.
    pub(super) fn apply_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let launch = crate::cli::launch();
        if let Some(rest) = launch.media_paths().get(1..) {
            queue_launch_media(&mut self.queue, rest);
        }
        if let Some(start) = launch.start {
            self.handle(Control::SeekTo(start), window, cx);
        }
        if let Some(volume) = launch.volume {
            self.property("volume", &volume.to_string(), cx);
        }
        if let Some(speed) = launch.speed {
            self.handle(Control::SetSpeed(speed), window, cx);
        }
        if launch.mute {
            self.property("mute", "yes", cx);
        }
        if launch.repeat {
            self.property("loop-file", "inf", cx);
        }
        for (file, command) in [
            (&launch.sub_file, "sub-add"),
            (&launch.audio_file, "audio-add"),
        ] {
            if let Some(path) = file
                .as_ref()
                .and_then(|file| std::env::current_dir().ok().map(|here| here.join(file)))
                && let Some(path) = path.to_str()
            {
                self.command(&[command, path, "select"], cx);
            }
        }
        if launch.play_and_exit {
            self.sleep = Some(Sleep::EndOfQueue);
            self.sleep_action = SleepAction::Quit;
        }
        if launch.fullscreen && !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        if launch.pip && self.pip.is_none() {
            self.handle(Control::Pip, window, cx);
        }
    }

    /// The key bookmarks are kept under: the local path, the remote video,
    /// or the stream's address.
    pub(super) fn bookmark_key(&self) -> Option<String> {
        Some(match self.source()? {
            Source::Local(path) => path.to_string_lossy().into_owned(),
            Source::Remote(remote) => format!("remote:{}:{}", remote.server_id, remote.video_id),
            Source::Stream { url, .. } => url.clone(),
        })
    }

    pub(super) fn bookmarks(&self) -> Vec<Bookmark> {
        self.bookmark_key()
            .and_then(|key| self.store.data.bookmarks.get(&key).cloned())
            .unwrap_or_default()
    }

    /// Adds a bookmark at the playing position, named after its time or
    /// the chapter it is in.
    pub(super) fn add_bookmark(&mut self) {
        let Some(key) = self.bookmark_key() else {
            return;
        };
        let time = self.snapshot.position;
        let chapter = self
            .snapshot
            .chapters
            .iter()
            .rev()
            .find(|chapter| chapter.time <= time + 0.25)
            .map(|chapter| chapter.title.clone())
            .filter(|title| !title.is_empty());
        let name = match chapter {
            Some(chapter) => format!("{chapter} · {}", format_time(time)),
            None => trf("Bookmark at {0}", &[&format_time(time)]),
        };
        let list = self.store.data.bookmarks.entry(key).or_default();
        if list.iter().any(|mark| (mark.time - time).abs() < 0.5) {
            self.show_status(tr("There is a bookmark here already"));
            return;
        }
        list.push(Bookmark { time, name });
        list.sort_by(|a, b| a.time.total_cmp(&b.time));
        self.persist();
        self.show_status(trf("Bookmarked {0}", &[&format_time(time)]));
    }

    pub(super) fn remove_bookmark(&mut self, index: usize) {
        let Some(key) = self.bookmark_key() else {
            return;
        };
        if let Some(list) = self.store.data.bookmarks.get_mut(&key) {
            if index < list.len() {
                list.remove(index);
            }
            if list.is_empty() {
                self.store.data.bookmarks.remove(&key);
            }
            self.persist();
        }
    }

    /// The sleep timer panel's rows.
    pub(super) fn sleep_timer_panel(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let heading = |text: &'static str| {
            div()
                .px_2()
                .pt_2()
                .pb_1()
                .text_size(t.font(11.))
                .text_color(t.muted)
                .child(text)
        };
        let state = match self.sleep {
            None => tr("Off").to_owned(),
            Some(Sleep::At(at)) => trf(
                "In {0}",
                &[&remaining(at.saturating_duration_since(Instant::now()))],
            ),
            Some(Sleep::EndOfVideo) => tr("At the end of this video").into(),
            Some(Sleep::EndOfQueue) => tr("At the end of the queue").into(),
        };
        let mut times = div().px_1().pb_1().flex().flex_wrap().gap_1();
        for minutes in SLEEP_MINUTES {
            times = times.child(self.button(
                ("sleep-minutes", minutes as usize),
                None,
                trf("{0} min", &[&minutes]),
                false,
                cx,
                move |this, _, cx| {
                    this.set_sleep(Some(Sleep::At(
                        Instant::now() + Duration::from_secs(minutes * 60),
                    )));
                    cx.notify();
                },
            ));
        }
        let mut ends = div().px_1().pb_1().flex().flex_wrap().gap_1();
        for (index, (label, sleep)) in [
            (tr("End of this video"), Sleep::EndOfVideo),
            (tr("End of the queue"), Sleep::EndOfQueue),
        ]
        .into_iter()
        .enumerate()
        {
            ends = ends.child(self.button(
                ("sleep-end", index),
                None,
                label,
                self.sleep == Some(sleep),
                cx,
                move |this, _, cx| {
                    this.set_sleep(Some(sleep));
                    cx.notify();
                },
            ));
        }
        let mut actions = div().px_1().pb_1().flex().flex_wrap().gap_1();
        for (index, (label, action)) in [
            (tr("Pause"), SleepAction::Pause),
            (tr("Quit Flick"), SleepAction::Quit),
        ]
        .into_iter()
        .enumerate()
        {
            actions = actions.child(self.button(
                ("sleep-action", index),
                None,
                label,
                self.sleep_action == action,
                cx,
                move |this, _, cx| {
                    this.sleep_action = action;
                    cx.notify();
                },
            ));
        }
        panel = panel
            .child(div().px_2().py_1().child(state))
            .child(heading(tr("After")))
            .child(times)
            .child(heading(tr("Or at")))
            .child(ends)
            .child(heading(tr("Then")))
            .child(actions);
        if self.sleep.is_some() {
            panel = panel.child(h_flex().px_1().pt_1().child(self.button(
                "sleep-off",
                Some("x"),
                tr("Turn Off"),
                false,
                cx,
                |this, _, cx| {
                    this.set_sleep(None);
                    cx.notify();
                },
            )));
        }
        panel
    }

    /// The bookmarks panel's rows: the video's bookmarks, then Add.
    pub(super) fn bookmarks_panel(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let bookmarks = self.bookmarks();
        if bookmarks.is_empty() {
            panel = panel.child(
                div()
                    .px_2()
                    .pb_2()
                    .text_color(t.muted)
                    .child(tr("No bookmarks in this video yet.")),
            );
        }
        for (index, bookmark) in bookmarks.into_iter().enumerate() {
            let time = bookmark.time;
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .id(("bookmark", index))
                            .flex_1()
                            .min_w(px(0.))
                            .px_2()
                            .py_1p5()
                            .rounded(px(t.radius))
                            .cursor_pointer()
                            .hover(|s| s.bg(t.control_hover))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(bookmark.name)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.handle(Control::SeekTo(time), window, cx)
                            })),
                    )
                    .child(self.icon_button(
                        ("bookmark-remove", index),
                        "x",
                        tr("Remove this bookmark"),
                        cx,
                        move |this, _, cx| {
                            this.remove_bookmark(index);
                            cx.notify();
                        },
                    )),
            );
        }
        panel.child(h_flex().px_1().pt_1().child(self.button(
            "bookmark-add",
            Some("plus"),
            trf(
                "Add Bookmark at {0}",
                &[&format_time(self.snapshot.position)],
            ),
            false,
            cx,
            |this, _, cx| {
                this.add_bookmark();
                cx.notify();
            },
        )))
    }
}

impl Flick {
    /// The song libmpv should play straight after this one: the next in the
    /// queue, when both are whole songs on this computer and nothing is set
    /// to stop or repeat at the end of this one.
    fn gapless_candidate(&self) -> Option<&std::path::Path> {
        if !self.file_loaded
            || self.cast_holds_player()
            || !(self.view == View::Player || self.pip.is_some())
            || self.snapshot.loop_file
            || self.snapshot.loop_start.is_some()
            || self.snapshot.eof
            || self.recording.is_some()
            || matches!(self.sleep, Some(Sleep::EndOfVideo))
        {
            return None;
        }
        let Some(Source::Local(path)) = self.source() else {
            return None;
        };
        let playing = self.queue.playing()?;
        if !flick_tags::is_audio(path) || playing.entry.end.is_some() {
            return None;
        }
        let next = self.queue.items().get(self.queue.next()?)?;
        let next_path = next.path()?;
        if next.entry.start.is_some()
            || next_path == path.as_path()
            || !flick_tags::is_audio(next_path)
            || playlist_ui::is_playlist(next_path)
            || !next_path.is_file()
            || self.incomplete_files.contains(next_path)
            || self.incomplete_torrent_file(next_path).is_some()
            || self.store.data.unverified_torrent_file(next_path).is_some()
        {
            return None;
        }
        Some(next_path)
    }

    /// Keeps libmpv's queued song in step with the queue. libmpv gets the
    /// path as opening it would load it, canonical.
    pub(super) fn follow_gapless(&mut self) {
        if self.gapless_adopting {
            // Until the song libmpv went on to is open, the queue still
            // names the one before it.
            return;
        }
        let wanted = self.gapless_candidate().map(std::path::Path::to_path_buf);
        if wanted.as_ref() == self.gapless_next.as_ref().map(|(path, _)| path) {
            return;
        }
        let wanted = wanted.and_then(|path| {
            let source = path.canonicalize().ok()?.to_str()?.to_owned();
            Some((path, source))
        });
        if let Some(player) = &self.player
            && player
                .set_next(wanted.as_ref().map(|(_, source)| source.as_str()))
                .is_ok()
        {
            self.gapless_next = wanted;
        }
    }

    /// libmpv went on to the queued song: open it as the queue would, which
    /// takes over what libmpv already plays instead of loading it again.
    pub(super) fn gapless_advanced(
        &mut self,
        source: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let queued = self.gapless_next.take();
        self.gapless_adopting = true;
        tracing::info!("Went on to the next song without a gap");
        match (self.queue.next(), queued) {
            (Some(index), Some((path, queued_source)))
                if queued_source == source
                    && self.queue.items().get(index).and_then(|item| item.path())
                        == Some(path.as_path()) =>
            {
                self.open_queue_item(index, player_ui::Origin::Pointer, window, cx)
            }
            _ => self.open(
                PathBuf::from(source),
                player_ui::Origin::Pointer,
                window,
                cx,
            ),
        }
    }
}

impl Flick {
    /// Adds a recording's teletext subtitle pages as subtitle tracks, to
    /// libmpv or AVFoundation's overlay, once read in the background; see
    /// `teletext`.
    pub(super) fn load_teletext(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let generation = self.open_generation;
        cx.spawn(async move |this, cx| {
            let scanned = path.clone();
            let pages = cx
                .background_executor()
                .spawn(async move { crate::teletext::scan(&scanned) })
                .await;
            let crate::teletext::Scanned {
                subtitles: pages,
                pages: browse,
            } = match pages {
                Ok(scanned) => scanned,
                Err(error) => {
                    tracing::debug!(error = %format!("{error:#}"), "No teletext read");
                    return;
                }
            };
            let folder = std::env::temp_dir().join("flick-teletext");
            let _ = std::fs::create_dir_all(&folder);
            let _ = this.update(cx, |this, cx| {
                if this.open_generation != generation {
                    return;
                }
                if !browse.is_empty() {
                    this.teletext = Some(browse);
                }
                let stem = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                for (page, cues) in pages.into_iter().filter(|(_, cues)| !cues.is_empty()) {
                    let file = folder.join(format!("{stem}.{:x}.{}.srt", page.number, page.language));
                    if std::fs::write(&file, crate::teletext::srt(&cues)).is_err() {
                        continue;
                    }
                    let Some(file) = file.to_str() else {
                        continue;
                    };
                    tracing::info!(page = %format!("{:x}", page.number), cues = cues.len(), "Teletext subtitles");
                    this.command(
                        &["sub-add", file, "auto", &crate::teletext::title(&page), &page.language],
                        cx,
                    );
                }
            });
        })
        .detach();
    }
}

impl Flick {
    /// The puzzle tile (0–15, row by row) under `position`, while the
    /// puzzle is on and the click lands on the picture.
    pub(super) fn puzzle_place(&self, position: gpui::Point<Pixels>) -> Option<u8> {
        self.video_adjust.puzzle?;
        let area = self.video_bounds.get();
        let (width, height) = self.player.as_ref()?.display_size()?;
        let (area_w, area_h) = (f32::from(area.size.width), f32::from(area.size.height));
        if area_w <= 0. || area_h <= 0. || width == 0 || height == 0 {
            return None;
        }
        // The picture fits the area, letterboxed.
        let scale = (area_w / width as f32).min(area_h / height as f32);
        let (shown_w, shown_h) = (width as f32 * scale, height as f32 * scale);
        let left = f32::from(area.origin.x) + (area_w - shown_w) / 2.;
        let top = f32::from(area.origin.y) + (area_h - shown_h) / 2.;
        let x = (f32::from(position.x) - left) / shown_w;
        let y = (f32::from(position.y) - top) / shown_h;
        if !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y) {
            return None;
        }
        Some((y * 4.).floor() as u8 * 4 + (x * 4.).floor() as u8)
    }
}

impl Flick {
    /// A recording's teletext page as it was at the playing moment, with
    /// the previous and next pages a click away, as VLC's teletext view.
    pub(super) fn teletext_panel(
        &self,
        panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let Some(pages) = &self.teletext else {
            return panel;
        };
        let number = self.teletext_page;
        let rows: Vec<String> = pages
            .at(number, self.snapshot.position)
            .map(<[String]>::to_vec)
            .unwrap_or_default();
        let step = |step: i32| {
            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if let Some(next) = this
                    .teletext
                    .as_ref()
                    .and_then(|pages| pages.step(this.teletext_page, step))
                {
                    this.teletext_page = next;
                    cx.notify();
                }
            }
        };
        let mut page = div()
            .mx_2()
            .mb_2()
            .p_2()
            .rounded(px(t.radius))
            .bg(gpui::black())
            .text_color(gpui::white())
            .font_family("Menlo")
            .text_size(px(10.))
            .line_height(px(12.));
        if rows.is_empty() {
            page = page.child(trf(
                "Page {0} isn't in this recording.",
                &[&format!("{number:x}")],
            ));
        }
        for row in rows {
            page = page.child(div().whitespace_nowrap().child(row));
        }
        panel
            .child(
                h_flex()
                    .px_1()
                    .pb_1()
                    .gap_1()
                    .child(self.button(
                        "teletext-previous",
                        Some("arrow-left"),
                        tr("Previous page"),
                        false,
                        cx,
                        step(-1),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_center()
                            .child(trf("Page {0}", &[&format!("{number:x}")])),
                    )
                    .child(self.button("teletext-next", None, tr("Next page"), false, cx, step(1))),
            )
            .child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_time_reads_naturally() {
        assert_eq!(remaining(Duration::from_secs(40)), "40 s");
        assert_eq!(remaining(Duration::from_secs(61)), "2 min");
        assert_eq!(remaining(Duration::from_secs(15 * 60)), "15 min");
        assert_eq!(remaining(Duration::from_secs(3900)), "1 h 05 min");
    }

    #[test]
    fn bookmarks_round_trip_through_settings() {
        let mut settings = crate::store::Settings::default();
        settings.bookmarks.insert(
            "/videos/a.mkv".into(),
            vec![Bookmark {
                time: 12.5,
                name: "Bookmark at 0:12".into(),
            }],
        );
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: crate::store::Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.bookmarks, settings.bookmarks);
        // Settings without bookmarks load with none.
        let old: crate::store::Settings = serde_json::from_str("{}").unwrap();
        assert!(old.bookmarks.is_empty());
    }

    #[test]
    fn flick_links_in_launch_queue_decode_streams_and_skip_refused() {
        let mut queue = crate::queue::Queue::default();
        queue_launch_media(
            &mut queue,
            &[
                PathBuf::from("flick://open?url=https%3A%2F%2Fexample.com%2Fa.mp4"),
                PathBuf::from("FLICK://OPEN?url=http://example.com/b.mp4"),
                PathBuf::from("flick://open?url=file:///etc/passwd"),
                PathBuf::from("flick:bad"),
                PathBuf::from("https://example.com/direct.mp4"),
                PathBuf::from("/videos/c.mkv"),
            ],
        );
        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &flick_core::playlist::Location::Url("https://example.com/a.mp4".into()),
                &flick_core::playlist::Location::Url("http://example.com/b.mp4".into()),
                &flick_core::playlist::Location::Url("https://example.com/direct.mp4".into()),
                &flick_core::playlist::Location::File(PathBuf::from("/videos/c.mkv")),
            ]
        );
    }

    #[test]
    fn launch_queue_url_after_isolated_local_video_is_reachable_by_up_next() {
        let mut queue = crate::queue::Queue::default();
        let first = PathBuf::from("/videos/solo.mkv");
        queue.replace(Vec::new(), &first, 1);
        queue_launch_media(
            &mut queue,
            &[PathBuf::from(
                "flick://open?url=https%3A%2F%2Fexample.com%2Fnext.mp4",
            )],
        );
        assert!(!queue.continuous);
        assert_eq!(queue.next(), Some(1));
        let next = next_up(&queue, &crate::store::Settings::default(), Some(&first));
        assert_eq!(
            next,
            Some(UpNext::Queued {
                id: queue.items()[1].id,
                title: "https://example.com/next.mp4".into(),
                path: None,
            })
        );
    }

    #[test]
    fn launch_queue_places_explicit_items_before_inferred_episodes_and_filters_schemes() {
        let mut queue = crate::queue::Queue::default();
        let ep1 = PathBuf::from("/shows/Show.S01E01.mkv");
        let ep2 = PathBuf::from("/shows/Show.S01E02.mkv");
        let ep3 = PathBuf::from("/shows/Show.S01E03.mkv");
        queue.replace(vec![ep1.clone(), ep2.clone(), ep3.clone()], &ep1, 1);

        queue_launch_media(
            &mut queue,
            &[
                PathBuf::from("flick://open?url=https%3A%2F%2Fexample.com%2Fnext.mp4"),
                PathBuf::from("srt://ingest.example.com:9000"),
                PathBuf::from("tcp://stream.example.com:1234"),
                PathBuf::from("bd:///Volumes/MOVIE"),
                PathBuf::from("archive:///Users/a/clips.zip|/ep1.mkv"),
                PathBuf::from("/videos/extra.mkv"),
            ],
        );

        let locations: Vec<_> = queue
            .items()
            .iter()
            .map(|item| &item.entry.location)
            .collect();
        assert_eq!(
            locations,
            vec![
                &flick_core::playlist::Location::File(ep1.clone()),
                &flick_core::playlist::Location::Url("https://example.com/next.mp4".into()),
                &flick_core::playlist::Location::Url("srt://ingest.example.com:9000".into()),
                &flick_core::playlist::Location::Url("tcp://stream.example.com:1234".into()),
                &flick_core::playlist::Location::File(PathBuf::from("/videos/extra.mkv")),
                &flick_core::playlist::Location::File(ep2),
                &flick_core::playlist::Location::File(ep3),
            ]
        );
        assert_eq!(queue.current(), Some(0));
        assert_eq!(queue.next(), Some(1));
        let next = next_up(&queue, &crate::store::Settings::default(), Some(&ep1));
        assert_eq!(
            next,
            Some(UpNext::Queued {
                id: queue.items()[1].id,
                title: "https://example.com/next.mp4".into(),
                path: None,
            })
        );
    }
}
