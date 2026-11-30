//! Open Blu-ray discs with their HDMV or BD-J menus off the UI thread, and route
//! the keys and pointer on the video surface to libbluray.

use super::*;
use crate::{
    bluray_nav::{ButtonInput, Command, Navigator, OpenError},
    bluray_player::View as BlurayView,
};
use std::path::Path;

pub(super) const BLURAY_SOURCE: &str = "flickbd://source/";

impl Flick {
    /// Plays a Blu-ray folder or image with its menus, as VLC does: HDMV
    /// menus, and BD-J menus when a Java runtime is installed. Otherwise,
    /// or without libbluray, plays its main title.
    pub(super) fn open_bluray(
        &mut self,
        device: &Path,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quitting || self.player.is_none() {
            return;
        }
        self.open_generation = self.open_generation.wrapping_add(1);
        let generation = self.open_generation;
        self.pending_open = None;
        let path = device.to_path_buf();
        let name = name.to_owned();
        let disc = path.clone();
        let open = cx
            .background_executor()
            .spawn(async move { Navigator::open(disc, crate::i18n::dvd_language().to_owned()) });
        cx.spawn_in(window, async move |this, cx| {
            let opened = open.await;
            let _ = this.update_in(cx, move |this, window, cx| {
                if this.open_generation == generation && !this.quitting {
                    this.finish_bluray_open(path, name, opened, window, cx);
                }
            });
        })
        .detach();
    }

    fn finish_bluray_open(
        &mut self,
        device: PathBuf,
        name: String,
        opened: std::result::Result<Navigator, OpenError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = Source::Stream {
            url: format!("{BLURAY_SOURCE}{}", device.to_string_lossy()),
            title: trf("{0} (Blu-ray)", &[&name]),
        };
        match opened {
            Ok(disc) => {
                self.persist();
                let Some(player) = &self.player else { return };
                self.srt_relay = None;
                set_network_profile(player, None);
                match player.load_bluray(disc) {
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
                    Err(error) => {
                        self.open_refused(&source, trf("Blu-ray navigation: {0}", &[&error]))
                    }
                }
            }
            Err(OpenError::Encrypted(reason)) => {
                tracing::warn!(%reason, "Blu-ray is encrypted");
                self.open_refused(
                    &source,
                    tr("This Blu-ray is encrypted. Flick plays encrypted discs only when libaacs and a key for the disc are installed.").into(),
                );
            }
            Err(OpenError::MissingLibrary) => {
                self.open_bluray_title(&device, &name, window, cx);
            }
            Err(OpenError::NeedsJava) => {
                tracing::info!("The Blu-ray's BD-J menus need a Java runtime");
                if self.open_bluray_title(&device, &name, window, cx) {
                    self.show_status(tr(
                        "This Blu-ray's menus need Java. Install a Java runtime to use them. Playing the main title.",
                    ));
                }
            }
            Err(OpenError::NoMenus(reason)) => {
                tracing::info!(%reason, "Playing the Blu-ray's main title");
                if self.open_bluray_title(&device, &name, window, cx) {
                    self.show_status(tr("Blu-ray menus are unavailable. Playing the main title."));
                }
            }
            Err(OpenError::Disc(error)) => {
                // libmpv's own Blu-ray input reports what it can.
                tracing::warn!(error = %format_args!("{error:#}"), "libbluray could not open the disc");
                self.open_bluray_title(&device, &name, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn bluray_view(&self) -> Option<BlurayView> {
        self.player.as_ref()?.bluray()
    }

    pub(crate) fn bluray_command(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Some(bluray) = self.bluray_view() {
            bluray.disc.command(command);
        } else {
            self.show_status(tr("Open a Blu-ray to use Blu-ray navigation."));
            cx.notify();
        }
    }

    /// Arrows and Return move between and press the buttons of a menu
    /// that is showing, whether always on or popped up.
    pub(super) fn bluray_key(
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
        let Some(bluray) = self.bluray_view().filter(|bluray| bluray.info.menu) else {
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
        if !event.is_held || !matches!(input, ButtonInput::Activate) {
            bluray.disc.button(input);
        }
        true
    }

    /// Consumes pointer motion and clicks on a showing menu, including
    /// its letterbox bars.
    pub(super) fn bluray_pointer(&self, point: gpui::Point<Pixels>, click: bool) -> bool {
        let Some(bluray) = self.bluray_view().filter(|bluray| bluray.info.menu) else {
            return false;
        };
        let bounds = self.video_bounds.get();
        if bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && let Some((x, y)) = bluray.osd.and_then(|osd| {
                osd.dvd_point(
                    f32::from(point.x - bounds.origin.x) / f32::from(bounds.size.width),
                    f32::from(point.y - bounds.origin.y) / f32::from(bounds.size.height),
                    (u32::from(bluray.info.size.0), u32::from(bluray.info.size.1)),
                )
            })
            && let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
        {
            bluray.disc.button(if click {
                ButtonInput::Click(x, y)
            } else {
                ButtonInput::Hover(x, y)
            });
        }
        true
    }
}
