use super::{
    chrome_ui::{popover, poster_frame, spinner, thumbnail},
    *,
};
use crate::i18n::{tr, trf};
use crate::{
    cast::{self, Command, Device, Event, Playback, SessionEvent, SessionState},
    motion,
};
use gpui::{AnyElement, FontWeight};

fn local_label() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("This Mac")
    } else {
        tr("This PC")
    }
}
const TRIGGER: &str = "player-cast";
const LOCAL_ROW: &str = "cast-local";

#[derive(Default)]
enum Search {
    #[default]
    Idle,
    Searching,
    Ready(Vec<Device>),
    Failed(String),
}

#[derive(Default)]
pub(super) struct CastUi {
    worker: Option<cast::Worker>,
    search: Search,
    search_id: u64,
    search_spinner: motion::Delayed,
    session_spinner: motion::Delayed,
    pub(super) session: cast::Session,
}

impl CastUi {
    fn send(&mut self, command: Command) -> bool {
        if self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.send(command))
        {
            return true;
        }
        self.worker = None;
        false
    }

    fn connect_worker(&mut self) -> bool {
        if self.worker.is_none() {
            match cast::Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => tracing::warn!(%error, "Could not start TV worker"),
            }
        }
        self.worker.is_some()
    }

    pub(super) fn apply_snapshot(&self, snapshot: &mut PlaybackSnapshot) {
        if let Some(playback) = self.session.state.playback() {
            snapshot.position = playback.position;
            snapshot.duration = playback.duration;
            snapshot.paused =
                !matches!(self.session.state, SessionState::Active(_)) || playback.paused;
            snapshot.volume = playback.volume;
            snapshot.muted = playback.muted;
            snapshot.speed = 1.;
            snapshot.eof = false;
            snapshot.buffering = playback.buffering;
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.send(Command::Shutdown);
        self.worker = None;
    }
}

impl Flick {
    pub(super) fn cast_holds_player(&self) -> bool {
        self.cast.session.state.target().is_some()
    }

    /// Whether volume and mute changes go nowhere: a TV that keeps its own
    /// volume, or a cast still starting or ending. It says so instead of a
    /// volume message; see [`Self::control_cast`].
    pub(super) fn cast_ignores_volume(&self) -> bool {
        match &self.cast.session.state {
            SessionState::Active(target) => !target.device.has_volume(),
            SessionState::Starting(_) | SessionState::Returning { .. } => true,
            _ => false,
        }
    }

    pub(super) fn playback_volume_limit(&self) -> f64 {
        if self.cast_holds_player() {
            100.
        } else {
            f64::from(self.store.data.player.max_volume)
        }
    }

    pub(super) fn toggle_cast_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(Menu::Cast) {
            self.close_cast_panel(window, cx);
            return;
        }
        self.menu = Some(Menu::Cast);
        if matches!(self.cast.search, Search::Idle) {
            self.search_cast(cx);
        }
        self.control_handle(&ElementId::from(LOCAL_ROW), cx)
            .focus(window);
        cx.notify();
    }

    pub(super) fn close_cast_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.control_handle(&ElementId::from(TRIGGER), cx)
            .focus(window);
        cx.notify();
    }

    fn search_cast(&mut self, cx: &mut Context<Self>) {
        self.cast.search_id = self.cast.search_id.wrapping_add(1);
        self.cast.search_spinner.reset();
        self.cast.search = if self.cast.connect_worker()
            && self.cast.send(Command::Discover(self.cast.search_id))
        {
            self.cast.search_spinner.update(true);
            Search::Searching
        } else {
            Search::Failed(tr("Casting is unavailable.").into())
        };
        cx.notify();
    }

    fn cast_to(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        if !self.file_loaded
            || matches!(
                self.cast.session.state,
                SessionState::Starting(_) | SessionState::Returning { .. }
            )
        {
            return;
        }
        let Some(source) = self.source().cloned() else {
            return;
        };
        let Some(player) = &self.player else { return };
        if let SessionState::Active(target) = &self.cast.session.state
            && (target.device.id(), target.device.kind()) == (device.id(), device.kind())
        {
            self.close_cast_panel(window, cx);
            return;
        }

        let active = self.cast.session.state.playback();
        let snapshot = player.snapshot();
        let mut initial = active.unwrap_or(Playback {
            position: seek_target(snapshot.position, 0., snapshot.duration),
            duration: snapshot.duration,
            paused: snapshot.paused || snapshot.eof,
            volume: snapshot.volume,
            muted: snapshot.muted,
            buffering: false,
        });
        initial.buffering = false;
        let library_video = source
            .local_path()
            .and_then(|path| self.store.data.video(path));
        let request = cast::Request {
            title: library_video.map_or_else(|| source.title(), |video| video.title.clone()),
            poster: library_video.and_then(|video| video.poster.clone()),
            tracks: snapshot.tracks,
            position: initial.position,
            source,
        };
        let partial = match &request.source {
            Source::Local(path) => self.incomplete_torrent_file(path).is_some(),
            _ => false,
        };
        let id = self.cast.session.begin(device.clone(), initial);

        if partial {
            if active.is_some() {
                self.cast.send(Command::Stop {
                    id: id.wrapping_sub(1),
                    sample: false,
                });
            }
            self.cast_event(
                id,
                SessionEvent::Failed(
                    tr("Wait for this download to finish before playing it on a TV.").into(),
                    None,
                ),
                cx,
            );
            return;
        }
        if let Err(error) = player.set_property("pause", "yes") {
            tracing::debug!(%error, "Could not pause local playback for TV");
            self.cast_event(
                id,
                SessionEvent::Failed(tr("Can't pause playback on this computer.").into(), None),
                cx,
            );
            return;
        }
        self.cast.session_spinner.reset();
        self.cast.session_spinner.update(true);
        self.close_pip(false, cx);
        self.up_next = None;
        self.scrubbing = false;
        self.scrub_target = None;
        self.timeline_hover.clear();
        self.cancel_preview();
        self.sync_native_video();
        if self.cast.connect_worker()
            && self.cast.send(Command::Start {
                id,
                device,
                request: Box::new(request),
                initial,
            })
        {
            self.cast.apply_snapshot(&mut self.snapshot);
            self.close_cast_panel(window, cx);
        } else {
            self.cast_event(
                id,
                SessionEvent::Failed(tr("Casting is unavailable.").into(), None),
                cx,
            );
        }
        cx.notify();
    }

    fn return_cast_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, sample)) = self.cast.session.return_here()
            && !self.cast.send(Command::Stop { id, sample })
        {
            self.cast_event(
                id,
                SessionEvent::Failed(tr("Casting is unavailable.").into(), None),
                cx,
            );
            return;
        }
        if matches!(self.cast.session.state, SessionState::Failed { .. }) {
            self.cast.session.clear();
        }
        self.cast.session_spinner.reset();
        self.close_cast_panel(window, cx);
    }

    pub(super) fn leave_cast(&mut self, keep_position: bool) {
        if let Some((id, playback)) = self.cast.session.clear() {
            self.cast.send(Command::Stop { id, sample: false });
            if keep_position {
                self.resume_from_cast(Playback {
                    paused: true,
                    ..playback
                });
            } else {
                self.sync_native_video();
            }
        }
    }

    pub(super) fn follow_cast(&mut self, cx: &mut Context<Self>) -> bool {
        if self.source().is_none() && self.cast_holds_player() {
            self.leave_cast(false);
        }
        let events: Vec<_> = self
            .cast
            .worker
            .iter()
            .flat_map(cast::Worker::events)
            .collect();
        let mut changed = false;
        for event in events {
            match event {
                Event::Devices(id, devices) if id == self.cast.search_id => {
                    self.cast.search = match devices {
                        Ok(devices) => Search::Ready(devices),
                        Err(message) => Search::Failed(message),
                    };
                    changed |= self.menu == Some(Menu::Cast);
                }
                Event::Session(id, event)
                    if id == self.cast.session.id && self.cast_holds_player() =>
                {
                    self.cast_event(id, event, cx);
                    changed = true;
                }
                _ => {}
            }
        }
        let was_visible = self.cast.search_spinner.visible();
        let visible = self
            .cast
            .search_spinner
            .update(matches!(self.cast.search, Search::Searching));
        changed |= self.menu == Some(Menu::Cast) && visible != was_visible;
        let was_visible = self.cast.session_spinner.visible();
        let working = matches!(
            self.cast.session.state,
            SessionState::Starting(_) | SessionState::Returning { .. }
        );
        let visible = self.cast.session_spinner.update(working);
        changed |= working && visible != was_visible;
        changed
    }

    fn cast_event(&mut self, id: u64, event: SessionEvent, cx: &mut Context<Self>) {
        if let Some(playback) = self.cast.session.apply(id, event) {
            self.resume_from_cast(playback);
            if matches!(self.cast.session.state, SessionState::Failed { .. }) {
                self.menu = Some(Menu::Cast);
            } else if self.menu == Some(Menu::Cast) {
                self.menu = None;
            }
            self.wake_controls(true, cx);
        }
    }

    fn resume_from_cast(&mut self, playback: Playback) {
        if let Some(player) = &self.player {
            let _ = player.seek(playback.position, true);
            let _ = player.set_property("pause", if playback.paused { "yes" } else { "no" });
            self.snapshot = player.snapshot();
            self.snapshot.position = playback.position;
            self.snapshot.paused = playback.paused;
            self.snapshot.eof = false;
        }
        self.sync_native_video();
    }

    pub(super) fn cast_command(&mut self, args: &[&str], cx: &mut Context<Self>) -> bool {
        use cast::Control as C;
        let command = match args {
            ["cycle", "pause"] => C::Pause(!self.snapshot.paused),
            ["cycle", "mute"] => C::Mute(!self.snapshot.muted),
            ["seek", value, _] => match value.parse::<f64>() {
                Ok(time) => C::Seek(time),
                Err(_) => return false,
            },
            _ => return false,
        };
        self.control_cast(command, cx)
    }

    pub(super) fn cast_property(
        &mut self,
        name: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        use cast::Control as C;
        let command = match name {
            "pause" => C::Pause(value == "yes"),
            "mute" => C::Mute(value == "yes"),
            "volume" => match value.parse::<f64>() {
                Ok(volume) => C::Volume(volume),
                Err(_) => return false,
            },
            _ => return false,
        };
        self.control_cast(command, cx)
    }

    pub(super) fn control_cast(&mut self, command: cast::Control, cx: &mut Context<Self>) -> bool {
        match &self.cast.session.state {
            SessionState::Active(target) => {
                if !target.device.has_volume()
                    && matches!(command, cast::Control::Volume(_) | cast::Control::Mute(_))
                {
                    self.show_status(tr("Change the volume on the TV"));
                    cx.notify();
                    return true;
                }
            }
            SessionState::Starting(_) | SessionState::Returning { .. } => return true,
            _ => return false,
        }
        let command = match command {
            cast::Control::Seek(time) if time.is_finite() => {
                cast::Control::Seek(seek_target(time, 0., self.snapshot.duration))
            }
            cast::Control::Volume(volume) if volume.is_finite() => {
                cast::Control::Volume(volume.clamp(0., 100.))
            }
            cast::Control::Seek(_) | cast::Control::Volume(_) => return true,
            command => command,
        };
        let id = self.cast.session.id;
        if !self.cast.send(Command::Control(id, command)) {
            self.cast_event(
                id,
                SessionEvent::Failed(tr("Casting is unavailable.").into(), None),
                cx,
            );
        } else {
            match command {
                cast::Control::Pause(paused) => self.snapshot.paused = paused,
                cast::Control::Seek(time) => self.snapshot.position = time,
                cast::Control::Mute(muted) => self.snapshot.muted = muted,
                cast::Control::Volume(volume) => self.snapshot.volume = volume,
            }
        }
        cx.notify();
        true
    }

    pub(super) fn cast_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let local = !self.cast_holds_player();
        let pending = matches!(
            self.cast.session.state,
            SessionState::Starting(_) | SessionState::Returning { .. }
        );
        let mut panel = popover(t)
            .id("cast-panel")
            .occlude()
            .p_1p5()
            .w(px(300.))
            .max_h(px(380.))
            .overflow_y_scroll()
            .text_size(t.font(13.))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(tr("Play on")))
                    .child(self.button(
                        "cast-search",
                        None,
                        tr("Search Again"),
                        false,
                        cx,
                        |this, window, cx| {
                            this.control_handle(&ElementId::from("cast-search"), cx)
                                .focus(window);
                            this.search_cast(cx);
                        },
                    )),
            )
            .child(
                self.cast_row(LOCAL_ROW.into(), local_label().into(), None, local, cx)
                    .a11y_click(
                        A11y::new(LOCAL_ROW, A11yRole::MenuItem, local_label()).selected(local),
                        cx.listener(|this, _, window, cx| this.return_cast_here(window, cx)),
                    ),
            );
        if let SessionState::Failed { device, message } = &self.cast.session.state {
            let device = device.clone();
            panel = panel
                .child(div().px_2().py_2().child(message.clone()))
                .child(self.button(
                    "cast-retry",
                    None,
                    tr("Try Again"),
                    true,
                    cx,
                    move |this, window, cx| {
                        this.cast_to(device.clone(), window, cx);
                    },
                ));
        }
        match &self.cast.search {
            Search::Idle => {}
            Search::Searching => {
                panel = panel.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .text_color(t.muted)
                        .child(
                            div()
                                .flex_none()
                                .size(px(14.))
                                .when(self.cast.search_spinner.visible(), |d| {
                                    d.child(spinner(t, "cast-discovery-spinner", 14., t.muted))
                                }),
                        )
                        .child(tr("Searching for TVs…")),
                );
            }
            Search::Ready(devices) => {
                if devices.is_empty()
                    && !matches!(self.cast.session.state, SessionState::Failed { .. })
                {
                    panel = panel.child(div().p_2().text_color(t.muted).child(tr("No TVs found. Check that the TV and this computer are on the same network.")));
                }
                for device in devices {
                    let device = device.clone();
                    let selected = self.cast.session.state.target().is_some_and(|target| {
                        (target.device.id(), target.device.kind()) == (device.id(), device.kind())
                    });
                    let row = self.cast_row(
                        format!("cast-{}-{}", device.kind(), device.id()).into(),
                        device.name().to_owned().into(),
                        Some(device.kind()),
                        selected,
                        cx,
                    );
                    panel = panel.child(row.when(!pending, |row| {
                        row.a11y_click(
                            A11y::new(
                                SharedString::from(format!(
                                    "cast-{}-{}",
                                    device.kind(),
                                    device.id()
                                )),
                                A11yRole::MenuItem,
                                device.name(),
                            )
                            .selected(selected),
                            cx.listener(move |this, _, window, cx| {
                                this.cast_to(device.clone(), window, cx)
                            }),
                        )
                    }));
                }
            }
            Search::Failed(message)
                if !matches!(self.cast.session.state, SessionState::Failed { .. }) =>
            {
                panel = panel.child(div().p_2().text_color(t.muted).child(message.clone()));
            }
            Search::Failed(_) => {}
        }
        A11y::new("cast-panel", A11yRole::Group, tr("Play on")).scope(panel)
    }

    fn cast_row(
        &self,
        id: SharedString,
        name: SharedString,
        kind: Option<&'static str>,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let id = ElementId::from(id);
        let tooltip = name.clone();
        let row = h_flex()
            .id(id.clone())
            .relative()
            .items_center()
            .gap_2()
            .p_2()
            .rounded(px(t.radius))
            .cursor_pointer()
            .hover(|row| row.bg(t.selection))
            .active(|row| row.bg(t.control_hover))
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .when(selected, |d| d.child(icon("check", 16., t.accent))),
            )
            .child(div().flex_1().min_w(px(0.)).truncate().child(name))
            .when_some(kind, |row, kind| {
                row.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(t.muted)
                        .text_size(t.font(11.))
                        .child(kind),
                )
            })
            .tooltip(move |_, cx| cx.new(|_| Hint(tooltip.clone())).into());
        self.focusable(row, &id, None, t.radius, (-2., -2.), cx)
    }

    pub(super) fn cast_overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let target = self.cast.session.state.target()?;
        let t = cx.theme();
        let name = target.device.name();
        let label = match self.cast.session.state {
            SessionState::Starting(_) => trf("Connecting to {0}…", &[&name]),
            SessionState::Active(_) => trf("Playing on {0}", &[&name]),
            SessionState::Returning { .. } => trf("Switching to {0}…", &[&local_label()]),
            _ => return None,
        };
        let working = !matches!(self.cast.session.state, SessionState::Active(_))
            && self.cast.session_spinner.visible();
        let title = self.source().map(Source::title).unwrap_or_default();
        let poster = self
            .path
            .as_ref()
            .and_then(|path| self.store.data.video(path))
            .and_then(|video| video.poster.clone());
        let placeholder = thumbnail(&title, 180., 102., t.radius, None);
        let picture = if let Some(poster) = poster {
            let fallback_title = title.clone();
            let radius = t.radius;
            poster_frame(&title, 180., 102., radius, None).child(
                img(poster)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .with_loading(move || {
                        thumbnail(&title, 180., 102., radius, None).into_any_element()
                    })
                    .with_fallback(move || {
                        thumbnail(&fallback_title, 180., 102., radius, None).into_any_element()
                    }),
            )
        } else {
            placeholder
        };
        let tooltip: SharedString = label.clone().into();
        Some(
            v_flex()
                .max_w(px(480.))
                .w_full()
                .px_6()
                .items_center()
                .gap_3()
                .text_color(rgb(0xffffff))
                .child(picture)
                .child(
                    h_flex()
                        .max_w_full()
                        .items_center()
                        .gap_2()
                        .when(working, |d| {
                            d.child(div().flex_none().child(spinner(
                                t,
                                "cast-session-spinner",
                                14.,
                                rgb(0xffffff),
                            )))
                        })
                        .child(
                            div()
                                .id("cast-overlay-title")
                                .min_w(px(0.))
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(t.font(18.))
                                .child(label)
                                .tooltip(move |_, cx| cx.new(|_| Hint(tooltip.clone())).into()),
                        ),
                )
                .when(
                    !matches!(self.cast.session.state, SessionState::Returning { .. }),
                    |d| {
                        d.child(self.button(
                            "cast-return",
                            None,
                            local_label(),
                            false,
                            cx,
                            |this, window, cx| {
                                this.return_cast_here(window, cx);
                            },
                        ))
                    },
                ),
        )
    }
}
