//! Bridges the DVD worker and libmpv on the player owner thread.

use crate::{
    bluray_player::{source_of, tracks},
    dvd_nav::{self, Info, Navigator, Presentation, Subpicture},
    dvd_spu::Osd,
    playback::{Chapter, PlaybackSnapshot, Player, StreamOpener, Track},
};
use anyhow::Result;
use std::{
    io,
    io::Write,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub struct Protocol(Mutex<Option<Arc<StreamOpener>>>);

impl Protocol {
    pub fn opener(self: &Arc<Self>) -> Arc<StreamOpener> {
        let protocol = self.clone();
        Arc::new(move |uri| {
            let open = protocol
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone()
                .ok_or_else(|| io::Error::other("No disc is open"))?;
            open(uri)
        })
    }

    pub(crate) fn set(&self, opener: Option<Arc<StreamOpener>>) {
        *self.0.lock().unwrap_or_else(|error| error.into_inner()) = opener;
    }
}

const OVERLAY: &str = "12";

/// Flick decodes a DVD's subpictures itself and lists its subpicture
/// streams as subtitle tracks with these ids, past any libmpv gives out.
pub const SUBPICTURE_TRACK: i64 = 1 << 32;

/// The physical subpicture stream of one of those track ids.
fn subpicture_track(id: &str) -> Option<u8> {
    let stream = id.parse::<i64>().ok()?.checked_sub(SUBPICTURE_TRACK)?;
    u8::try_from(stream).ok().filter(|&stream| stream < 32)
}

#[derive(Clone)]
pub struct View {
    pub disc: Arc<Navigator>,
    pub segment: u64,
    pub info: Info,
    pub osd: Option<Osd>,
}

pub struct Playback {
    disc: Arc<Navigator>,
    protocol: Arc<Protocol>,
    segment: Option<u64>,
    audio: Option<i32>,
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
            audio: None,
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
        self.overlays.clear(player);
        self.presentation = None;
        self.audio = None;
        player.load_dvd_segment(&format!("{}://{segment}", dvd_nav::PROTOCOL))?;
        self.segment = Some(segment);
        Ok(true)
    }

    pub fn present(&mut self, player: &Player, snapshot: &PlaybackSnapshot) -> Option<View> {
        let segment = self.segment?;
        let presentation = self
            .disc
            .present(segment, snapshot.position, snapshot.eof)?;
        if let Some(physical) = presentation
            .audio
            .filter(|&physical| Some(physical) != self.audio)
            && let Some(id) = dvd_audio_track(player, physical)
        {
            let _ = player.set_property("aid", &id.to_string());
            self.audio = Some(physical);
        }
        let info = &presentation.info;
        let osd = if info.buttons > 0 || presentation.picture.is_some() {
            player
                .diagnostic_property("osd-dimensions")
                .and_then(|value| serde_json::from_str::<Osd>(&value).ok())
        } else {
            None
        };
        self.overlays
            .update(player, presentation.picture.clone(), info.size, osd);
        let view = View {
            disc: self.disc.clone(),
            segment,
            info: info.clone(),
            osd,
        };
        self.presentation = Some(presentation);
        Some(view)
    }

    /// Tells the disc about a track the viewer chose in Flick's menu.
    /// Returns the value to give libmpv: a subpicture stream is Flick's to
    /// draw, so libmpv shows no subtitle track for it.
    pub fn choose_track(&self, player: &Player, name: &str, value: &str) -> String {
        let title = self
            .presentation
            .as_ref()
            .map_or(0, |presentation| presentation.info.title);
        let subpicture = subpicture_track(value);
        match name {
            "aid" => {
                if let Some(source) = source_of(&tracks(player), "audio", value) {
                    self.disc
                        .command(dvd_nav::Command::Audio((source & 7) as u8), title);
                }
            }
            "sid" => {
                // Another subtitle replaces the disc's, as one would in libmpv.
                self.disc
                    .command(dvd_nav::Command::Subpicture(subpicture), title);
                if subpicture.is_some() {
                    return "no".into();
                }
            }
            "secondary-sid" if subpicture.is_some() => return "no".into(),
            _ => {}
        }
        value.to_owned()
    }

    pub fn augment(&self, snapshot: &mut PlaybackSnapshot) {
        if let Some(presentation) = &self.presentation {
            snapshot
                .tracks
                .retain(|track| track.kind != "sub" || track.external_path.is_some());
            let streams = &presentation.streams;
            // MPEG program streams name no languages; the disc does.
            for track in &mut snapshot.tracks {
                if track.kind == "audio"
                    && track.language.is_empty()
                    && let Some(source) = track.source
                    && let Some(stream) = streams
                        .audio
                        .iter()
                        .find(|stream| i64::from(stream.physical) == source & 7)
                {
                    track.language = stream.language.clone();
                }
            }
            snapshot
                .tracks
                .extend(streams.subpictures.iter().map(|stream| Track {
                    id: SUBPICTURE_TRACK + i64::from(stream.physical),
                    kind: "sub".into(),
                    title: if stream.language.is_empty() {
                        crate::i18n::trf("Track {0}", &[&(stream.physical + 1)])
                    } else {
                        String::new()
                    },
                    language: stream.language.clone(),
                    selected: streams.subpicture == Some(stream.physical),
                    codec: Some("dvd_subtitle".into()),
                    ..Track::default()
                }));
            snapshot.eof &= presentation.terminal;
            snapshot.position = presentation.position;
            if let Some(title) = presentation.info.title_info() {
                if title.duration > 0. {
                    snapshot.duration = title.duration;
                    snapshot.position = snapshot.position.min(title.duration);
                }
                snapshot.chapters = title
                    .starts
                    .iter()
                    .map(|&time| Chapter {
                        title: String::new(),
                        time,
                    })
                    .collect();
            } else {
                snapshot.duration = 0.;
                snapshot.position = 0.;
            }
        }
    }

    pub fn seek(&self, position: f64) {
        if let Some(presentation) = &self.presentation
            && presentation.info.title > 0
        {
            let max = presentation
                .info
                .title_info()
                .map_or(0., |title| title.duration);
            let position = if max > 0. {
                position.min((max - 0.05).max(0.))
            } else {
                position
            };
            let title = presentation.info.title;
            let command = if presentation.terminal && position == 0. {
                dvd_nav::Command::Title(title)
            } else {
                dvd_nav::Command::Seek(position)
            };
            self.disc.command(command, title);
        }
    }

    pub fn resume_still(&self) -> bool {
        if let Some(presentation) = &self.presentation
            && presentation.holding
            && presentation.info.buttons == 0
        {
            self.disc
                .command(dvd_nav::Command::SkipStill, presentation.info.title);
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

fn dvd_audio_track(player: &Player, physical: i32) -> Option<i64> {
    let tracks: Vec<serde_json::Value> =
        serde_json::from_str(&player.diagnostic_property("track-list")?).ok()?;
    tracks.into_iter().find_map(|track| {
        // lavf's PES stream IDs encode the physical DVD audio index in the
        // low bits for AC-3, MPEG audio, LPCM, DTS, and SDDS.
        let source = track["src-id"].as_i64()?;
        if track["type"] == "audio" && source & 7 == i64::from(physical) {
            return track["id"].as_i64();
        }
        None
    })
}

#[derive(Default)]
struct Overlay {
    current: Option<(Subpicture, (u32, u32), Osd)>,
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

    fn update(
        &mut self,
        player: &Player,
        picture: Option<Subpicture>,
        size: (u32, u32),
        osd: Option<Osd>,
    ) {
        let wanted = picture.zip(osd).map(|(picture, osd)| (picture, size, osd));
        if wanted == self.current {
            return;
        }
        let Some((picture, size, osd)) = &wanted else {
            self.clear(player);
            return;
        };
        let Some(image) = picture
            .picture
            .overlay(&picture.clut, picture.highlight, *size, *osd)
        else {
            self.clear(player);
            return;
        };
        let result = (|| -> Result<_> {
            // libmpv maps the previous file. Publish an independent file
            // before releasing that mapping, including when resizing.
            let mut file = tempfile::Builder::new()
                .prefix("flick-dvd-spu-")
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
                tracing::warn!(%error, "DVD subpicture overlay failed");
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
        dvd_nav::{ButtonInput, tests::fixture},
        playback::VideoFrame,
    };
    use anyhow::{Context, ensure};
    use std::{
        path::Path,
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

    fn wait_picture(
        dvd: &mut Playback,
        player: &Player,
        wants: impl Fn(&View, &VideoFrame, &PlaybackSnapshot, bool) -> bool,
    ) -> Result<(View, VideoFrame)> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            for event in player.poll_events() {
                if let crate::playback::PlayerEvent::Failed(error) = event {
                    anyhow::bail!("{error}");
                }
            }
            if let Some((_, error)) = dvd.error() {
                anyhow::bail!("{error}");
            }
            dvd.next_segment(player)?;
            let snapshot = player.cached_snapshot();
            let frame = player.render(800, 600)?;
            if let Some(view) = dvd.present(player, &snapshot)
                && let Some(frame) = frame.filter(|frame| frame.picture)
                && wants(&view, &frame, &snapshot, dvd.overlays.file.is_some())
            {
                return Ok((view, frame));
            }
            ensure!(
                Instant::now() < deadline,
                "Timed out waiting for DVD frame (position {}, eof {}, OSD {:?})",
                snapshot.position,
                snapshot.eof,
                player.diagnostic_property("osd-dimensions")
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn highlight(frame: &VideoFrame, x: usize, y: usize) -> bool {
        let at = (y * frame.width as usize + x) * 4;
        let [b, g, r, _] = frame.pixels[at..at + 4].try_into().unwrap();
        r > 175 && g > 130 && b < 90
    }

    #[test]
    #[ignore = "requires libdvdnav, libmpv and FLICK_TEST_DVD"]
    fn real_dvd_libmpv_renders_menu_highlights_and_plays_extras() -> Result<()> {
        let disc = Arc::new(fixture()?);
        let protocol = Arc::new(Protocol::default());
        let player = Player::new()?;
        player.register_protocol(dvd_nav::PROTOCOL, protocol.opener())?;
        let mut dvd = Playback::new(disc.clone(), protocol);

        let (menu, play) = wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.info.buttons == 4 && highlight(frame, 120, 301) && !highlight(frame, 335, 301)
        })?;
        let output = std::env::var_os("FLICK_TEST_DVD_PICTURES").map(std::path::PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output)?;
            let video = output.join("menu-video.png");
            player.command(&[
                "screenshot-to-file",
                video.to_str().context("Invalid screenshot path")?,
                "video",
            ])?;
            save_frame(&play, &output.join("menu-play.png"))?;
        }

        disc.button(ButtonInput::Right, menu.segment);
        let (menu, chapter) = wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.segment == menu.segment
                && !highlight(frame, 120, 301)
                && highlight(frame, 335, 301)
        })?;
        if let Some(output) = &output {
            let window = output.join("menu-window.png");
            if let Err(error) = player.command(&[
                "screenshot-to-file",
                window.to_str().context("Invalid screenshot path")?,
                "window",
            ]) {
                println!("libmpv window screenshot unavailable: {error}");
            }
            save_frame(&chapter, &output.join("menu-chapter.png"))?;
        }

        let osd = menu.osd.context("Missing OSD geometry")?;
        let (x, y) = osd
            .dvd_point(0.84, 0.55, menu.info.size)
            .context("Extras outside video")?;
        disc.button(ButtonInput::Hover(x, y), menu.segment);
        let (menu, extras) = wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.segment == menu.segment
                && highlight(frame, 580, 301)
                && !highlight(frame, 335, 301)
        })?;
        if let Some(output) = &output {
            save_frame(&extras, &output.join("menu-extras.png"))?;
        }
        disc.button(ButtonInput::Click(x, y), menu.segment);
        let (_, pressed) = wait_picture(&mut dvd, &player, |view, frame, _, _| {
            let at = (301 * frame.width as usize + 580) * 4;
            let [blue, green, red, _] = frame.pixels[at..at + 4].try_into().unwrap();
            view.segment == menu.segment && green > 190 && red < 110 && blue > 100
        })?;
        if let Some(output) = &output {
            save_frame(&pressed, &output.join("menu-activated.png"))?;
        }
        let (_, title) = wait_picture(&mut dvd, &player, |view, _, snapshot, _| {
            view.info.title == 2 && snapshot.position >= 0.3
        })?;
        assert_ne!(title.pixels, extras.pixels);
        if let Some(output) = &output {
            save_frame(&title, &output.join("title-extras.png"))?;
        }

        let (_, caption) = wait_picture(&mut dvd, &player, |view, _, snapshot, overlay| {
            view.info.title == 2 && (1.2..2.8).contains(&snapshot.position) && overlay
        })?;
        assert_eq!(
            player
                .diagnostic_property("audio-params/samplerate")
                .as_deref(),
            Some("48000")
        );
        assert_eq!(player.diagnostic_property("sid").as_deref(), Some("no"));
        if let Some(output) = &output {
            save_frame(&caption, &output.join("title-extras-caption.png"))?;
        }
        wait_picture(&mut dvd, &player, |view, _, snapshot, overlay| {
            view.info.title == 2 && snapshot.position >= 3.2 && !overlay
        })?;
        wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.info.buttons == 4 && highlight(frame, 120, 301)
        })?;
        println!(
            "libmpv: three moving highlights; Extras played with 48 kHz audio and a timed DVD subpicture, then returned to the menu"
        );
        Ok(())
    }

    fn audio_source(player: &Player) -> Option<String> {
        player.diagnostic_property("current-tracks/audio/src-id")
    }

    /// The fixture's title 1 subtitle: its black box, left of the text,
    /// over the test pattern's yellow bar, at 800 x 600.
    fn subpicture_shown(frame: &VideoFrame) -> bool {
        [(272, 446), (272, 470)].into_iter().all(|(x, y)| {
            let at = (y * frame.width as usize + x) * 4;
            let [b, g, r, _] = frame.pixels[at..at + 4].try_into().unwrap();
            r < 60 && g < 60 && b < 60
        })
    }

    #[test]
    #[ignore = "requires libdvdnav, libmpv and FLICK_TEST_DVD"]
    fn real_dvd_libmpv_follows_the_discs_audio_and_subpictures() -> Result<()> {
        let disc = Arc::new(fixture()?);
        let protocol = Arc::new(Protocol::default());
        let player = Player::new()?;
        player.register_protocol(dvd_nav::PROTOCOL, protocol.opener())?;
        let mut dvd = Playback::new(disc.clone(), protocol);
        let output = std::env::var_os("FLICK_TEST_DVD_PICTURES").map(std::path::PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output)?;
        }

        // Down from Play to Audio 2, whose commands choose audio stream 1,
        // turn on subpicture stream 0, and play title 1.
        let (menu, _) = wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.info.buttons == 4 && highlight(frame, 120, 301)
        })?;
        disc.button(ButtonInput::Down, menu.segment);
        wait_picture(&mut dvd, &player, |view, frame, _, _| {
            view.segment == menu.segment
                && highlight(frame, 335, 398)
                && !highlight(frame, 120, 301)
        })
        .context("Audio 2 selected")?;
        disc.button(ButtonInput::Activate, menu.segment);
        let (_, frame) = wait_picture(&mut dvd, &player, |view, frame, snapshot, overlay| {
            view.info.title == 1
                && snapshot.position >= 1.
                && overlay
                && subpicture_shown(frame)
                && audio_source(&player).as_deref() == Some("129")
        })
        .context("Title 1 with audio 2 and subtitles")?;
        let mut snapshot = player.cached_snapshot();
        dvd.augment(&mut snapshot);
        let subtitles = snapshot
            .tracks
            .iter()
            .filter(|track| track.kind == "sub")
            .collect::<Vec<_>>();
        assert_eq!(subtitles.len(), 1, "{subtitles:?}");
        assert_eq!(
            (subtitles[0].id, subtitles[0].language.as_str()),
            (SUBPICTURE_TRACK, "en")
        );
        assert!(subtitles[0].selected);
        let mut audio = snapshot
            .tracks
            .iter()
            .filter(|track| track.kind == "audio")
            .map(|track| (track.source, track.language.as_str(), track.selected))
            .collect::<Vec<_>>();
        audio.sort();
        assert_eq!(
            audio,
            [(Some(0x80), "en", false), (Some(0x81), "ja", true)],
            "the disc names the program stream's languages"
        );
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-audio-2-subtitles.png"))?;
            let window = output.join("title-1-subtitles-window.png");
            player.command(&[
                "screenshot-to-file",
                window.to_str().context("Invalid screenshot path")?,
                "window",
            ])?;
        }

        // Flick's menu: subtitles off, back on, then English audio.
        assert_eq!(dvd.choose_track(&player, "sid", "no"), "no");
        player.set_property("sid", "no")?;
        wait_picture(&mut dvd, &player, |view, _, snapshot, overlay| {
            view.info.title == 1 && (0.6..5.).contains(&snapshot.position) && !overlay
        })
        .context("Subtitles off")?;
        // Each frame renders before the overlay changes, so skip one. Then
        // none shows the subtitle for longer than the gaps between its
        // lines.
        wait_picture(&mut dvd, &player, |_, _, _, _| true)?;
        let start = player.cached_snapshot().position;
        let shown = std::cell::Cell::new(0);
        let (_, frame) = wait_picture(&mut dvd, &player, |_, frame, snapshot, _| {
            shown.set(shown.get() + usize::from(subpicture_shown(frame)));
            snapshot.position >= start + 1.2
        })?;
        assert_eq!(shown.get(), 0, "frames with the subtitle turned off");
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-subtitles-off.png"))?;
        }
        let track = SUBPICTURE_TRACK.to_string();
        assert_eq!(
            dvd.choose_track(&player, "sid", &track),
            "no",
            "Flick draws it"
        );
        let (_, frame) = wait_picture(&mut dvd, &player, |view, frame, snapshot, overlay| {
            view.info.title == 1
                && (0.6..7.4).contains(&snapshot.position)
                && overlay
                && subpicture_shown(frame)
        })
        .context("Subtitles back on")?;
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-subtitles-on-again.png"))?;
        }
        let english = tracks(&player)
            .iter()
            .find(|track| track["type"] == "audio" && track["src-id"].as_i64() == Some(0x80))
            .and_then(|track| track["id"].as_i64())
            .context("No English track")?
            .to_string();
        let value = dvd.choose_track(&player, "aid", &english);
        player.set_property("aid", &value)?;
        wait_picture(&mut dvd, &player, |view, _, _, _| {
            view.info.title == 1 && audio_source(&player).as_deref() == Some("128")
        })
        .context("English")?;
        // libdvdnav agrees, so the disc's next event keeps English.
        let until = Instant::now() + Duration::from_millis(600);
        while Instant::now() < until {
            wait_picture(&mut dvd, &player, |_, _, _, _| true)?;
        }
        assert_eq!(audio_source(&player).as_deref(), Some("128"));
        println!(
            "libmpv: Audio 2 played title 1 with AC-3 0x81 and Flick drew subpicture stream 0; \
             Flick's menu listed it in English, turned it off and on, and chose English 0x80"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires libdvdnav, libmpv and FLICK_TEST_DVD"]
    fn real_dvd_actor_publishes_the_new_frame_generation() -> Result<()> {
        use crate::playback_actor::PlayerProxy;
        let (proxy, ready) = PlayerProxy::start(
            Arc::new(|_| Err(io::Error::other("No torrent streams in the DVD test"))),
            None,
        )?;
        let mut frames = ready.blocking_recv()?.map_err(anyhow::Error::msg)?;
        proxy.load_dvd(fixture()?)?;

        let mut menu = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            proxy.set_render_target(800, 600);
            for event in proxy.poll_events() {
                if let crate::playback::PlayerEvent::Failed(error) = event {
                    anyhow::bail!("{error}");
                }
            }
            if let Some(view) = proxy.dvd()
                && let Ok((generation, Ok(frame))) = frames.try_recv()
                && generation == proxy.frame_generation()
                && frame.picture
            {
                if view.info.buttons == 4 && highlight(&frame, 120, 301) && menu.is_none() {
                    menu = Some(generation);
                    assert!(
                        !proxy.snapshot().eof,
                        "A menu still is not the end of the disc"
                    );
                    view.disc.button(ButtonInput::Left, view.segment);
                    view.disc.button(ButtonInput::Activate, view.segment);
                } else if view.info.title == 2 && menu.is_some_and(|menu| generation > menu) {
                    println!(
                        "Playback actor: menu and Extras delivered as separate frame generations"
                    );
                    break;
                }
            }
            ensure!(
                Instant::now() < deadline,
                "Playback actor did not present both DVD segments"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
