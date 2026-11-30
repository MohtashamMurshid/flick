//! Open discs off the UI thread and route the controls on the video surface.

use super::*;
use crate::{
    dvd_nav::{ButtonInput, Command, Navigator, OpenError},
    dvd_player::View as DvdView,
};

pub(super) const DVD_SOURCE: &str = "flickdvd://source/";

impl Flick {
    pub(super) fn open_dvd(
        &mut self,
        path: PathBuf,
        fallback_parts: Option<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quitting || self.player.is_none() {
            return;
        }
        self.open_generation = self.open_generation.wrapping_add(1);
        let generation = self.open_generation;
        self.pending_open = None;
        let device = path.clone();
        let open = cx
            .background_executor()
            .spawn(async move { Navigator::open(device, crate::i18n::dvd_language().to_owned()) });
        cx.spawn_in(window, async move |this, cx| {
            let opened = open.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                if this.open_generation == generation && !this.quitting {
                    this.finish_dvd_open(path, fallback_parts, opened, window, cx);
                }
            });
        })
        .detach();
    }

    fn finish_dvd_open(
        &mut self,
        path: PathBuf,
        fallback_parts: Option<Vec<PathBuf>>,
        opened: std::result::Result<Navigator, OpenError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let title = trf("{0} (DVD)", &[&name]);
        let source = Source::Stream {
            url: format!("{DVD_SOURCE}{}", path.to_string_lossy()),
            title: title.clone(),
        };
        match (opened, fallback_parts) {
            (Ok(disc), _) => {
                self.persist();
                let Some(player) = &self.player else { return };
                self.srt_relay = None;
                set_network_profile(player, None);
                match player.load_dvd(disc) {
                    Ok(()) => self.begin_playback(
                        source,
                        playlist_ui::PlaybackStart {
                            resume: 0.,
                            streaming: true,
                            queued: None,
                        },
                        player_ui::Origin::Pointer,
                        window,
                        cx,
                    ),
                    Err(error) => self.open_refused(&source, trf("DVD navigation: {0}", &[&error])),
                }
            }
            (Err(OpenError::MissingLibrary), Some(parts)) => {
                if self.open_titled_stream(
                    media_open::concat_url(&parts),
                    title,
                    player_ui::Origin::Pointer,
                    window,
                    cx,
                ) {
                    self.show_status(tr("DVD navigation is unavailable. Playing the main title."));
                }
            }
            (Err(_), None) => self.open_bluray(&path, &name, window, cx),
            (Err(OpenError::Disc(error)), Some(_)) => {
                self.open_refused(&source, trf("DVD navigation: {0}", &[&error]));
            }
        }
        cx.notify();
    }

    pub(super) fn dvd_view(&self) -> Option<DvdView> {
        self.player.as_ref()?.dvd()
    }

    pub(crate) fn dvd_command(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Some(dvd) = self.dvd_view() {
            dvd.disc.command(command, dvd.info.title);
        } else {
            self.show_status(tr("Open a DVD to use DVD navigation."));
            cx.notify();
        }
    }

    pub(super) fn dvd_key(
        &self,
        event: &KeyDownEvent,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        if self.view != View::Player
            || self.palette.is_some()
            || self.menu.is_some()
            || self.text_focused(window, cx)
            || window
                .focused(cx)
                .is_some_and(|focused| self.is_control_handle(&focused))
        {
            return false;
        }
        let Some(dvd) = self.dvd_view() else {
            return false;
        };
        let input = match event.keystroke.key.as_str() {
            "up" => ButtonInput::Up,
            "down" => ButtonInput::Down,
            "left" => ButtonInput::Left,
            "right" => ButtonInput::Right,
            "enter" | "return" => ButtonInput::Activate,
            _ => return false,
        };
        if dvd.info.buttons == 0 {
            return false;
        }
        if !event.is_held || !matches!(input, ButtonInput::Activate) {
            dvd.disc.button(input, dvd.segment);
        }
        true
    }

    /// Consumes clicks on a DVD menu surface, including its letterbox bars.
    pub(super) fn dvd_pointer(&self, point: gpui::Point<Pixels>, click: bool) -> bool {
        let Some(dvd) = self.dvd_view().filter(|dvd| dvd.info.buttons > 0) else {
            return false;
        };
        let bounds = self.video_bounds.get();
        if bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && let Some((x, y)) = dvd.osd.and_then(|osd| {
                osd.dvd_point(
                    f32::from(point.x - bounds.origin.x) / f32::from(bounds.size.width),
                    f32::from(point.y - bounds.origin.y) / f32::from(bounds.size.height),
                    dvd.info.size,
                )
            })
        {
            let input = if click {
                ButtonInput::Click(x, y)
            } else {
                ButtonInput::Hover(x, y)
            };
            dvd.disc.button(input, dvd.segment);
        }
        true
    }
}
