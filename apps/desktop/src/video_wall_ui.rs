//! The video wall from the player: opening and closing it, and keeping its
//! windows on whichever engine draws the picture. See `video_wall`.

use super::*;
use crate::video_wall::Grid;

impl Flick {
    /// Whether this computer can show a video wall: where video is drawn on
    /// a Core Animation layer.
    pub(super) fn video_wall_available(&self) -> bool {
        cfg!(target_os = "macos") && self.native_video.is_some()
    }

    /// The wall's layout, if one is open.
    pub(super) fn video_wall_grid(&self) -> Option<Grid> {
        #[cfg(target_os = "macos")]
        {
            self.video_wall.as_ref().map(crate::video_wall::Wall::grid)
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// Opens the wall in `grid`, replacing one that is open, or closes it
    /// with `None` or the layout it already has.
    pub(super) fn set_video_wall(&mut self, grid: Option<Grid>, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let same = self.video_wall_grid() == grid;
            // Dropping the wall closes its windows.
            self.video_wall = None;
            if let Some(grid) = grid.filter(|_| !same)
                && let Some(native) = &self.native_video
            {
                let aspect = self
                    .player
                    .as_ref()
                    .and_then(|player| player.display_size())
                    .filter(|&(width, height)| width > 0 && height > 0)
                    .map_or(16. / 9., |(width, height)| {
                        f64::from(width) / f64::from(height)
                    });
                match crate::video_wall::Wall::open(grid, aspect, native.layer()) {
                    Ok(wall) => {
                        self.video_wall = Some(wall);
                        self.follow_video_wall(cx);
                    }
                    Err(error) => {
                        self.error = Some(trf(
                            "The video wall could not open. {0}",
                            &[&format_args!("{error:#}")],
                        ));
                    }
                }
            }
            cx.notify();
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (grid, cx);
    }

    /// On each tick: ends the wall when one of its windows was closed or
    /// playback stopped, keeps its windows on the current engine's picture,
    /// and returns the size libmpv should draw at for them, if it draws.
    pub(super) fn follow_video_wall(&mut self, cx: &mut Context<Self>) -> Option<(u32, u32)> {
        #[cfg(target_os = "macos")]
        {
            use crate::video_wall::Picture;
            let stopped = self.source().is_none();
            let picture = match self
                .player
                .as_ref()
                .and_then(|player| player.native_player_object())
            {
                Some(player) => Picture::Player(player),
                None => Picture::Surface,
            };
            let wall = self.video_wall.as_mut()?;
            if stopped || wall.closed_by_user() {
                self.video_wall = None;
                cx.notify();
                return None;
            }
            wall.show(picture);
            if let Some((video, geometry)) = self
                .player
                .as_ref()
                .and_then(|player| player.native_video_geometry())
            {
                wall.place_player(video, geometry);
            }
            (picture == Picture::Surface).then(|| wall.target())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = cx;
            None
        }
    }
}
