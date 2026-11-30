//! Bridges the Blu-ray worker and libmpv on the player owner thread.

use crate::{
    bluray_nav::{self, Info, Navigator, Presentation},
    bluray_overlay::Picture,
    dvd_player::Protocol,
    dvd_spu::Osd,
    playback::{Chapter, PlaybackSnapshot, Player},
};
use anyhow::Result;
use std::{io::Write, sync::Arc};

const OVERLAY: &str = "13";

#[derive(Clone)]
pub struct View {
    pub disc: Arc<Navigator>,
    pub info: Info,
    pub osd: Option<Osd>,
    pub position: f64,
}

pub struct Playback {
    disc: Arc<Navigator>,
    protocol: Arc<Protocol>,
    segment: Option<u64>,
    overlays: Overlay,
    presentation: Option<Presentation>,
}

impl Playback {
    pub fn new(disc: Arc<Navigator>, protocol: Arc<Protocol>) -> Self {
        protocol.set(Some(disc.opener()));
        Self {
            disc,
            protocol,
            segment: None,
            overlays: Overlay::default(),
            presentation: None,
        }
    }

    pub fn error(&self) -> Option<(bool, String)> {
        self.disc
            .initial_error()
            .map(|error| (true, error))
            .or_else(|| self.disc.error().map(|error| (false, error)))
    }

    pub fn next_segment(&mut self, player: &Player) -> Result<bool> {
        let Some(segment) = self
            .disc
            .segment()
            .filter(|&segment| Some(segment) != self.segment)
        else {
            return Ok(false);
        };
        self.presentation = None;
        player.load_bluray_segment(&format!("{}://{segment}", bluray_nav::PROTOCOL))?;
        self.segment = Some(segment);
        Ok(true)
    }

    pub fn present(&mut self, player: &Player, snapshot: &PlaybackSnapshot) -> Option<View> {
        let segment = self.segment?;
        let presentation = self
            .disc
            .present(segment, snapshot.position, snapshot.eof)?;
        let osd = if presentation.info.menu || presentation.picture.is_some() {
            player
                .diagnostic_property("osd-dimensions")
                .and_then(|value| serde_json::from_str::<Osd>(&value).ok())
        } else {
            None
        };
        self.overlays
            .update(player, presentation.picture.clone(), osd);
        let view = View {
            disc: self.disc.clone(),
            info: presentation.info.clone(),
            osd,
            position: presentation.position,
        };
        self.presentation = Some(presentation);
        Some(view)
    }

    pub fn augment(&self, snapshot: &mut PlaybackSnapshot) {
        let Some(presentation) = &self.presentation else {
            return;
        };
        let info = &presentation.info;
        snapshot.eof &= presentation.terminal;
        if info.interactive() || info.duration <= 0. {
            // Menus have no timeline to show, as libbluray asks.
            snapshot.duration = 0.;
            snapshot.position = 0.;
            snapshot.chapters.clear();
            return;
        }
        snapshot.duration = info.duration;
        snapshot.position = presentation.position.min(info.duration);
        snapshot.chapters = info
            .chapters
            .iter()
            .map(|&time| Chapter {
                title: String::new(),
                time,
            })
            .collect();
    }

    pub fn seek(&self, position: f64) {
        if let Some(presentation) = &self.presentation
            && !presentation.info.interactive()
            && presentation.info.duration > 0.
        {
            let end = (presentation.info.duration - 0.05).max(0.);
            self.disc
                .command(bluray_nav::Command::Seek(position.clamp(0., end)));
        }
    }

    pub fn resume_still(&self) -> bool {
        if let Some(presentation) = &self.presentation
            && presentation.holding
            && !presentation.info.menu
        {
            self.disc.command(bluray_nav::Command::SkipStill);
            return true;
        }
        false
    }

    pub fn clear(&mut self, player: &Player) {
        self.overlays.clear(player);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.protocol.set(None);
    }
}

#[derive(Default)]
struct Overlay {
    current: Option<(Arc<Picture>, Osd)>,
    file: Option<tempfile::NamedTempFile>,
}

impl Overlay {
    fn clear(&mut self, player: &Player) {
        if self.file.is_some() {
            let _ = player.command(&["overlay-remove", OVERLAY]);
        }
        self.current = None;
        self.file = None;
    }

    fn update(&mut self, player: &Player, picture: Option<Arc<Picture>>, osd: Option<Osd>) {
        let wanted = picture.zip(osd);
        if wanted == self.current {
            return;
        }
        let Some((picture, osd)) = &wanted else {
            self.clear(player);
            return;
        };
        let Some(image) = picture.overlay(*osd) else {
            self.clear(player);
            return;
        };
        let result = (|| -> Result<_> {
            // libmpv maps the previous file. Publish an independent file
            // before releasing that mapping, including when resizing.
            let mut file = tempfile::Builder::new()
                .prefix("flick-bluray-menu-")
                .tempfile()?;
            file.write_all(&image.bytes)?;
            let path = file.path().to_string_lossy();
            player.command(&[
                "overlay-add",
                OVERLAY,
                &image.x.to_string(),
                &image.y.to_string(),
                &path,
                "0",
                "bgra",
                &image.width.to_string(),
                &image.height.to_string(),
                &(image.width * 4).to_string(),
            ])?;
            Ok(file)
        })();
        self.current = wanted;
        match result {
            Ok(file) => self.file = Some(file),
            Err(error) => {
                tracing::warn!(%error, "Blu-ray menu overlay failed");
                if self.file.is_some() {
                    let _ = player.command(&["overlay-remove", OVERLAY]);
                    self.file = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bluray_nav::{ButtonInput, tests::fixture},
        playback::{PlayerEvent, VideoFrame},
    };
    use anyhow::{Context, ensure};
    use std::{
        path::{Path, PathBuf},
        thread,
        time::{Duration, Instant},
    };

    fn save_frame(frame: &VideoFrame, path: &Path) -> Result<()> {
        let mut rgba = frame.pixels.clone();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::save_buffer(
            path,
            &rgba,
            frame.width,
            frame.height,
            image::ColorType::Rgba8,
        )?;
        Ok(())
    }

    /// Drives the player as the playback actor does: a segment is
    /// presented once libmpv has loaded it, so the previous file's end
    /// isn't taken for this one's.
    struct Harness {
        bluray: Playback,
        player: Player,
        loaded: bool,
    }

    impl Harness {
        fn wait(
            &mut self,
            wants: impl Fn(u64, &View, &VideoFrame, &PlaybackSnapshot) -> bool,
        ) -> Result<(u64, View, VideoFrame, PlaybackSnapshot)> {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                for event in self.player.poll_events() {
                    match event {
                        PlayerEvent::Failed(error) => anyhow::bail!("{error}"),
                        PlayerEvent::FileLoaded => self.loaded = true,
                        _ => {}
                    }
                }
                if let Some((_, error)) = self.bluray.error() {
                    anyhow::bail!("{error}");
                }
                if self.bluray.next_segment(&self.player)? {
                    self.loaded = false;
                }
                let snapshot = self.player.cached_snapshot();
                let frame = self.player.render(800, 600)?;
                if self.loaded
                    && let Some(view) = self.bluray.present(&self.player, &snapshot)
                    && let Some(frame) = frame.filter(|frame| frame.picture)
                {
                    let mut augmented = snapshot.clone();
                    self.bluray.augment(&mut augmented);
                    let segment = self.bluray.segment.unwrap_or_default();
                    if wants(segment, &view, &frame, &augmented) {
                        return Ok((segment, view, frame, augmented));
                    }
                }
                ensure!(
                    Instant::now() < deadline,
                    "Timed out waiting for a Blu-ray frame (position {}, eof {})",
                    snapshot.position,
                    snapshot.eof,
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// 1920 × 1080 graphics in an 800 × 600 render: 800 × 450 at y = 75.
    fn color(frame: &VideoFrame, plane_x: u32, plane_y: u32) -> [u8; 3] {
        let x = (plane_x * 800 / 1920) as usize;
        let y = (75 + plane_y * 450 / 1080) as usize;
        let at = (y * frame.width as usize + x) * 4;
        let [b, g, r, _] = frame.pixels[at..at + 4].try_into().unwrap();
        [r, g, b]
    }

    /// The top edge of the fixture's button at `x`: yellow when selected.
    fn selected(frame: &VideoFrame, x: u32) -> bool {
        let [r, g, b] = color(frame, x + 220, 624);
        r > 200 && (150..235).contains(&g) && b < 90
    }

    fn activated(frame: &VideoFrame, x: u32) -> bool {
        let [r, g, b] = color(frame, x + 220, 624);
        r < 110 && g > 190 && b > 100
    }

    fn screenshot(player: &Player, output: &Path, name: &str, mode: &str) -> Result<()> {
        let path = output.join(name);
        if let Err(error) = player.command(&[
            "screenshot-to-file",
            path.to_str().context("Invalid screenshot path")?,
            mode,
        ]) {
            println!("libmpv {mode} screenshot unavailable: {error}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires libbluray, libmpv and FLICK_TEST_BLURAY"]
    fn real_bluray_libmpv_composites_the_menu_and_plays_the_chosen_chapter() -> Result<()> {
        let disc = Arc::new(fixture()?);
        let protocol = Arc::new(Protocol::default());
        let player = Player::new()?;
        player.register_protocol(bluray_nav::PROTOCOL, protocol.opener())?;
        let mut run = Harness {
            bluray: Playback::new(disc.clone(), protocol),
            player,
            loaded: false,
        };
        let output = std::env::var_os("FLICK_TEST_BLURAY_PICTURES").map(PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output)?;
        }

        let (menu_segment, menu, frame, snapshot) = run.wait(|_, view, frame, _| {
            view.info.menu && selected(frame, 200) && !selected(frame, 740)
        })?;
        assert_eq!(menu.info.title, 0);
        assert_eq!(snapshot.duration, 0., "a menu shows no timeline");
        if let Some(output) = &output {
            save_frame(&frame, &output.join("menu-play.png"))?;
            screenshot(&run.player, output, "menu-video.png", "video")?;
            screenshot(&run.player, output, "menu-window.png", "window")?;
        }

        disc.button(ButtonInput::Right);
        let (_, menu, frame, _) = run.wait(|segment, _, frame, _| {
            segment == menu_segment && !selected(frame, 200) && selected(frame, 740)
        })?;
        if let Some(output) = &output {
            save_frame(&frame, &output.join("menu-chapter-2.png"))?;
        }

        // Pointer: hover over Extras, through the window's letterbox.
        let osd = menu.osd.context("Missing OSD geometry")?;
        let (x, y) = osd
            .dvd_point(
                1500. / 1920. * 0.999,
                0.5 + 0.75 * (700. / 1080. - 0.5),
                (1920, 1080),
            )
            .context("Extras outside the video")?;
        disc.button(ButtonInput::Hover(x as u16, y as u16));
        let (_, _, frame, _) = run.wait(|segment, _, frame, _| {
            segment == menu_segment && selected(frame, 1280) && !selected(frame, 740)
        })?;
        if let Some(output) = &output {
            save_frame(&frame, &output.join("menu-extras.png"))?;
        }

        // Back to Chapter 2 and press it: the activated color, then title 1
        // from 2 seconds.
        disc.button(ButtonInput::Left);
        run.wait(|segment, _, frame, _| segment == menu_segment && selected(frame, 740))?;
        disc.button(ButtonInput::Activate);
        let pressed =
            run.wait(|segment, _, frame, _| segment == menu_segment && activated(frame, 740));
        if let (Ok((_, _, frame, _)), Some(output)) = (&pressed, &output) {
            save_frame(frame, &output.join("menu-activated.png"))?;
        }
        let (title_segment, title, frame, snapshot) =
            run.wait(|_, view, _, snapshot| view.info.title == 1 && snapshot.position >= 2.3)?;
        assert_ne!(title_segment, menu_segment);
        assert_eq!(snapshot.duration, 4.);
        assert_eq!(snapshot.chapters.len(), 2);
        assert!(!selected(&frame, 740), "the menu is gone");
        assert_eq!(title.info.chapter(snapshot.position), 2);
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-chapter-2.png"))?;
        }

        // The title ends and the disc returns to its menu.
        let (_, _, frame, _) =
            run.wait(|_, view, frame, _| view.info.title == 0 && selected(frame, 200))?;
        if let Some(output) = &output {
            save_frame(&frame, &output.join("menu-again.png"))?;
        }
        println!(
            "libmpv: the composited menu moved from Play to Chapter 2 and Extras; Chapter 2 played title 1 from 2 s, then the menu returned"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires libbluray, libmpv and FLICK_TEST_BLURAY"]
    fn real_bluray_actor_keeps_the_view_across_segments() -> Result<()> {
        use crate::playback_actor::PlayerProxy;
        let (proxy, ready) = PlayerProxy::start(
            Arc::new(|_| {
                Err(std::io::Error::other(
                    "No torrent streams in the Blu-ray test",
                ))
            }),
            None,
        )?;
        let mut frames = ready.blocking_recv()?.map_err(anyhow::Error::msg)?;
        proxy.load_bluray(fixture()?)?;

        let mut menu = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            proxy.set_render_target(800, 600);
            for event in proxy.poll_events() {
                if let PlayerEvent::Failed(error) = event {
                    anyhow::bail!("{error}");
                }
            }
            let view = proxy.bluray();
            // Once shown, the view stays through the switch to the title,
            // so commands sent meanwhile still reach the disc.
            ensure!(
                menu.is_none() || view.is_some(),
                "The Blu-ray view went away between segments"
            );
            if let Some(view) = view
                && let Ok((generation, Ok(frame))) = frames.try_recv()
                && generation == proxy.frame_generation()
                && frame.picture
            {
                if view.info.menu && view.info.title == 0 && selected(&frame, 200) && menu.is_none()
                {
                    menu = Some(generation);
                    assert!(
                        !proxy.snapshot().eof,
                        "A menu still is not the end of the disc"
                    );
                    view.disc.button(ButtonInput::Activate);
                } else if view.info.title == 1 && menu.is_some_and(|menu| generation > menu) {
                    println!(
                        "Playback actor: menu and title 1 delivered as separate frame generations"
                    );
                    break;
                }
            }
            ensure!(
                Instant::now() < deadline,
                "Playback actor did not present both Blu-ray segments"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
