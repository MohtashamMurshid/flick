//! Bridges the Blu-ray worker and libmpv on the player owner thread.

use crate::{
    bluray_nav::{self, Info, Navigator, Presentation, Streams},
    bluray_overlay::Picture,
    dvd_player::Protocol,
    dvd_spu::Osd,
    playback::{Chapter, PlaybackSnapshot, Player, Track},
};
use anyhow::Result;
use serde_json::Value;
use std::{io::Write, sync::Arc};

/// libmpv draws overlays in order of their ids: text subtitles, then the
/// menus over them, as a disc's graphics planes stack.
const OVERLAY: &str = "13";
const TEXT_OVERLAY: &str = "12";
/// The transport stream's null packets.
const NULL_PID: i64 = 0x1fff;
/// Flick's menu ids for the disc's text subtitle streams, which aren't in
/// the stream libmpv plays: this plus libbluray's stream number. Above
/// `dvd_player::SUBPICTURE_TRACK`, so the second-subtitle list, which only
/// libmpv's tracks belong in, leaves them out too.
pub const TEXT_TRACK: i64 = 1 << 33;

/// libbluray's stream number of one of those track ids.
fn text_track(id: &str) -> Option<u32> {
    let number = id.parse::<i64>().ok()?.checked_sub(TEXT_TRACK)?;
    u32::try_from(number)
        .ok()
        .filter(|&number| number > 0 && number < 0x1000)
}

/// libmpv's tracks, from `track-list`.
pub(crate) fn tracks(player: &Player) -> Vec<Value> {
    player
        .diagnostic_property("track-list")
        .and_then(|list| serde_json::from_str(&list).ok())
        .unwrap_or_default()
}

/// The demuxer's own ID of libmpv's track `id`: a transport stream PID,
/// or an MPEG program stream ID. `None` for an external file's track.
pub(crate) fn source_of(tracks: &[Value], kind: &str, id: &str) -> Option<i64> {
    let id = id.parse::<i64>().ok()?;
    let track = tracks
        .iter()
        .find(|track| track["type"] == kind && track["id"].as_i64() == Some(id))?;
    if track["external"].as_bool() == Some(true) {
        return None;
    }
    track["src-id"].as_i64()
}

/// Selects the track of `kind` whose demuxer ID matches, or none, unless
/// it is selected already. Returns false when no such track is listed.
fn select_source(player: &Player, tracks: &[Value], kind: &str, source: Option<i64>) -> bool {
    let property = if kind == "audio" { "aid" } else { "sid" };
    let wanted = match source {
        Some(source) => tracks.iter().find(|track| {
            track["type"] == kind
                && track["external"].as_bool() != Some(true)
                && track["src-id"].as_i64() == Some(source)
        }),
        None => None,
    };
    if source.is_some() && wanted.is_none() {
        return false;
    }
    let selected = tracks
        .iter()
        .find(|track| track["type"] == kind && track["selected"].as_bool() == Some(true));
    if wanted.map(|track| &track["id"]) == selected.map(|track| &track["id"]) {
        return true;
    }
    let value = wanted
        .and_then(|track| track["id"].as_i64())
        .map_or_else(|| "no".to_owned(), |id| id.to_string());
    if let Err(error) = player.set_property(property, &value) {
        tracing::warn!(%error, property, "Could not follow the disc's stream");
    }
    true
}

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
    text: Overlay,
    presentation: Option<Presentation>,
    /// The segment and stream choice last applied to libmpv's tracks.
    streams: Option<(u64, u64)>,
}

impl Playback {
    pub fn new(disc: Arc<Navigator>, protocol: Arc<Protocol>) -> Self {
        protocol.set(Some(disc.opener()));
        Self {
            disc,
            protocol,
            segment: None,
            overlays: Overlay::new(OVERLAY),
            text: Overlay::new(TEXT_OVERLAY),
            presentation: None,
            streams: None,
        }
    }

    /// Selects the audio and subtitle tracks the disc chose, once per
    /// segment and per change. Each segment is a new libmpv file.
    fn follow_streams(&mut self, player: &Player, segment: u64, streams: Streams) {
        if self.streams == Some((segment, streams.generation)) {
            return;
        }
        let tracks = tracks(player);
        // libmpv has not listed this segment's tracks yet.
        if !tracks.iter().any(|track| track["type"] == "video") {
            return;
        }
        if let Some(pid) = streams.audio
            && !select_source(player, &tracks, "audio", Some(i64::from(pid)))
        {
            tracing::debug!(pid, "The disc's audio stream is not in the segment");
        }
        let subtitle = streams.subtitle.map(i64::from);
        if !select_source(player, &tracks, "sub", subtitle) {
            select_source(player, &tracks, "sub", None);
        }
        self.streams = Some((segment, streams.generation));
    }

    /// Tells the disc about a track the viewer chose in Flick's menu, so its
    /// commands see the same choice, as VLC does. Returns the value for
    /// libmpv: a text subtitle stream is Flick's to draw, so libmpv shows
    /// no subtitle track for it.
    pub fn choose_track(&self, player: &Player, name: &str, value: &str) -> String {
        if let Some(number) = text_track(value) {
            if name == "sid" {
                self.disc.command(bluray_nav::Command::TextSubtitle(number));
            }
            return "no".into();
        }
        let command = match (name, value) {
            ("sid", "no") => Some(bluray_nav::Command::Subtitle(None)),
            ("aid" | "sid", _) => {
                let kind = if name == "aid" { "audio" } else { "sub" };
                source_of(&tracks(player), kind, value)
                    .and_then(|pid| u16::try_from(pid).ok())
                    .map(|pid| match name {
                        "aid" => bluray_nav::Command::Audio(pid),
                        _ => bluray_nav::Command::Subtitle(Some(pid)),
                    })
            }
            _ => None,
        };
        if let Some(command) = command {
            self.disc.command(command);
        }
        value.to_owned()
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
        self.follow_streams(player, segment, presentation.streams);
        let osd = if presentation.info.menu
            || presentation.picture.is_some()
            || presentation.text.is_some()
        {
            player
                .diagnostic_property("osd-dimensions")
                .and_then(|value| serde_json::from_str::<Osd>(&value).ok())
        } else {
            None
        };
        self.text.update(player, presentation.text.clone(), osd);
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
        // Discs pad their aligned units with null packets, which libmpv
        // can list as a track of their own.
        snapshot
            .tracks
            .retain(|track| track.source != Some(NULL_PID));
        for track in &mut snapshot.tracks {
            if track.language.is_empty()
                && track.external_path.is_none()
                && let Some(source) = track.source
                && let Some((_, language)) = presentation
                    .languages
                    .iter()
                    .find(|(pid, _)| i64::from(*pid) == source)
            {
                track.language = language.clone();
            }
        }
        // Text subtitles, which Flick draws, after libmpv's PG tracks.
        let streams = presentation.streams;
        snapshot.tracks.extend(
            presentation
                .text_streams
                .iter()
                .map(|(number, language)| Track {
                    id: TEXT_TRACK + i64::from(*number),
                    kind: "sub".into(),
                    // Told apart from a PG track in the same language.
                    title: crate::i18n::trf(
                        "{0} (text)",
                        &[&if language.is_empty() {
                            crate::i18n::trf("Track {0}", &[number])
                        } else {
                            language.clone()
                        }],
                    ),
                    language: language.clone(),
                    selected: streams.text
                        && streams.subtitles_on
                        && streams.subtitle_number == *number,
                    codec: Some("hdmv_text_subtitle".into()),
                    ..Track::default()
                }),
        );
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
        self.text.clear(player);
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.protocol.set(None);
    }
}

struct Overlay {
    id: &'static str,
    current: Option<(Arc<Picture>, Osd)>,
    file: Option<tempfile::NamedTempFile>,
}

impl Overlay {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            current: None,
            file: None,
        }
    }

    fn clear(&mut self, player: &Player) {
        if self.file.is_some() {
            let _ = player.command(&["overlay-remove", self.id]);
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
                self.id,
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
                    let _ = player.command(&["overlay-remove", self.id]);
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
        bluray_nav::{
            ButtonInput,
            tests::{bdj_fixture, fixture, fixture_in},
        },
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
            self.wait_for(|segment, view, frame, snapshot, _| wants(segment, view, frame, snapshot))
        }

        /// As `wait`, with libmpv to query too.
        fn wait_for(
            &mut self,
            wants: impl Fn(u64, &View, &VideoFrame, &PlaybackSnapshot, &Player) -> bool,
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
                    if wants(segment, &view, &frame, &augmented, &self.player) {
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

    /// The top edge of the fixture's second-row button at `x`.
    fn selected_below(frame: &VideoFrame, x: u32) -> bool {
        let [r, g, b] = color(frame, x + 220, 834);
        r > 200 && (150..235).contains(&g) && b < 90
    }

    /// The fixture's subtitle box, cyan, left of its text.
    fn subtitle_shown(frame: &VideoFrame) -> bool {
        let [r, g, b] = color(frame, 600, 1000);
        r < 80 && g > 150 && b > 170
    }

    fn source(player: &Player, kind: &str) -> Option<String> {
        player.diagnostic_property(&format!("current-tracks/{kind}/src-id"))
    }

    /// libmpv's id for the track of `kind` from demuxer ID `source`.
    fn track_id(player: &Player, kind: &str, source: i64) -> Result<String> {
        tracks(player)
            .iter()
            .find(|track| track["type"] == kind && track["src-id"].as_i64() == Some(source))
            .and_then(|track| track["id"].as_i64())
            .map(|id| id.to_string())
            .with_context(|| format!("No {kind} track from {source:#x}"))
    }

    #[test]
    #[ignore = "requires libbluray, libmpv and FLICK_TEST_BLURAY"]
    fn real_bluray_libmpv_follows_the_discs_audio_and_subtitles() -> Result<()> {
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

        // The menu, in English: libmpv plays PID 0x1100, without subtitles.
        let (menu_segment, ..) = run.wait_for(|_, view, frame, _, player| {
            view.info.menu
                && selected(frame, 200)
                && source(player, "audio").as_deref() == Some("4352")
        })?;
        assert_eq!(source(&run.player, "sub"), None, "no subtitles");

        // Audio 2: libmpv switches to PID 0x1101 while the menu holds.
        disc.button(ButtonInput::Down);
        run.wait(|segment, _, frame, _| segment == menu_segment && selected_below(frame, 200))?;
        disc.button(ButtonInput::Activate);
        run.wait_for(|segment, _, _, _, player| {
            segment == menu_segment && source(player, "audio").as_deref() == Some("4353")
        })
        .context("Audio 2 on the menu")?;

        // Subtitles: title 1 plays with audio 2 and PID 0x1200's subtitles,
        // which libmpv draws.
        disc.button(ButtonInput::Right);
        run.wait(|segment, _, frame, _| segment == menu_segment && selected_below(frame, 740))?;
        disc.button(ButtonInput::Activate);
        let (title_segment, _, frame, snapshot) = run
            .wait_for(|_, view, frame, snapshot, player| {
                view.info.title == 1
                    && snapshot.position >= 0.6
                    && source(player, "audio").as_deref() == Some("4353")
                    && source(player, "sub").as_deref() == Some("4608")
                    && subtitle_shown(frame)
            })
            .context("title 1 with audio 2 and subtitles")?;
        let subtitle = snapshot
            .tracks
            .iter()
            .find(|track| track.kind == "sub" && track.selected)
            .context("Flick's menu shows the subtitle track")?;
        assert_eq!(subtitle.source, Some(0x1200));
        // Named from the disc's stream table, without libbluray's null
        // packets.
        let mut listed = snapshot
            .tracks
            .iter()
            .filter(|track| track.kind != "video")
            .map(|track| (track.kind.as_str(), track.source, track.language.as_str()))
            .collect::<Vec<_>>();
        listed.sort();
        assert_eq!(
            listed,
            [
                ("audio", Some(0x1100), "eng"),
                ("audio", Some(0x1101), "jpn"),
                ("sub", Some(0x1200), "eng"),
            ]
        );
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-audio-2-subtitles.png"))?;
            screenshot(&run.player, output, "title-1-subtitles.png", "subtitles")?;
        }

        // Choices in Flick's menu go to libbluray, whose events keep them:
        // English audio, then subtitles off.
        let english = track_id(&run.player, "audio", 0x1100)?;
        run.bluray.choose_track(&run.player, "aid", &english);
        run.player.set_property("aid", &english)?;
        run.wait_for(|segment, _, _, _, player| {
            segment == title_segment && source(player, "audio").as_deref() == Some("4352")
        })?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while disc.streams().audio != Some(0x1100) {
            ensure!(
                Instant::now() < deadline,
                "libbluray kept {:?}",
                disc.streams()
            );
            thread::sleep(Duration::from_millis(10));
        }
        run.bluray.choose_track(&run.player, "sid", "no");
        run.player.set_property("sid", "no")?;
        let (_, _, frame, _) = run
            .wait_for(|segment, _, frame, _, player| {
                segment == title_segment
                    && source(player, "sub").is_none()
                    && !subtitle_shown(frame)
            })
            .context("subtitles off")?;
        assert!(!disc.streams().subtitles_on);
        // A later stream event must not bring the subtitles back.
        thread::sleep(Duration::from_millis(300));
        run.wait(|_, _, _, _| true)?;
        assert_eq!(source(&run.player, "sub"), None);
        if let Some(output) = &output {
            save_frame(&frame, &output.join("title-1-english-no-subtitles.png"))?;
        }
        println!(
            "libmpv: English (0x1100) by default; Audio 2 switched to 0x1101 on the menu; \
             Subtitles played title 1 with 0x1101 and the drawn PG subtitles (0x1200); \
             Flick's English and subtitles-off choices reached libbluray"
        );
        Ok(())
    }

    /// The render's band for the fixture's text subtitles: plane rows 660
    /// to 840.
    fn text_band(frame: &VideoFrame) -> impl Iterator<Item = (usize, [u8; 3])> + '_ {
        let (from, to) = (75 + 660 * 450 / 1080, 75 + 840 * 450 / 1080);
        (from..to).flat_map(move |y| {
            (0..800).map(move |x| {
                let at = (y * frame.width as usize + x) * 4;
                let [b, g, r, _] = frame.pixels[at..at + 4].try_into().unwrap();
                (x, [r, g, b])
            })
        })
    }

    /// White text of the fixture's text subtitles.
    fn text_pixels(frame: &VideoFrame) -> usize {
        text_band(frame)
            .filter(|(_, rgb)| rgb.iter().all(|&c| c > 235))
            .count()
    }

    /// The columns of the yellow second line of the two-line dialog:
    /// "Line two" is narrower than "Ligne deux".
    fn yellow_extent(frame: &VideoFrame) -> (usize, usize) {
        text_band(frame)
            .filter(|(_, [r, g, b])| *r > 230 && (180..235).contains(g) && *b < 80)
            .fold((usize::MAX, 0), |(from, to), (x, _)| {
                (from.min(x), to.max(x))
            })
    }

    fn harness(disc: Arc<Navigator>) -> Result<Harness> {
        let protocol = Arc::new(Protocol::default());
        let player = Player::new()?;
        player.register_protocol(bluray_nav::PROTOCOL, protocol.opener())?;
        Ok(Harness {
            bluray: Playback::new(disc, protocol),
            player,
            loaded: false,
        })
    }

    #[test]
    #[ignore = "requires libbluray, libmpv and FLICK_TEST_BLURAY"]
    fn real_bluray_libmpv_draws_and_switches_text_subtitles() -> Result<()> {
        // In French, the disc turns on its French text subtitles for Extras.
        let disc = Arc::new(fixture_in("fr")?);
        let mut run = harness(disc.clone())?;
        let output = std::env::var_os("FLICK_TEST_BLURAY_PICTURES").map(PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output)?;
        }
        run.wait(|_, view, _, _| view.info.menu)?;
        disc.command(bluray_nav::Command::Title(2));
        // The second dialog, from 1.6 s, in a frame drawn well after it
        // began: each frame is rendered before the overlay is updated.
        let (extras, _, frame, snapshot) = run
            .wait(|_, view, frame, snapshot| {
                let line = yellow_extent(frame);
                view.info.title == 2 && snapshot.position >= 1.8 && line.1 > line.0
            })
            .context("French text subtitles in the frame")?;
        run.player.set_property("pause", "yes")?;
        let french_line = yellow_extent(&frame);
        if let Some(output) = &output {
            save_frame(&frame, &output.join("textst-libmpv-fra.png"))?;
        }
        // Flick's list: the PG track from libmpv, then the two text
        // streams, named from the disc, with French chosen and libmpv
        // drawing no subtitle of its own.
        let mut subtitles = snapshot
            .tracks
            .iter()
            .filter(|track| track.kind == "sub")
            .map(|track| (track.id, track.language.as_str(), track.selected))
            .collect::<Vec<_>>();
        let pg = subtitles.remove(0);
        assert_eq!((pg.1, pg.2), ("eng", false));
        assert_eq!(
            subtitles,
            [
                (TEXT_TRACK + 2, "eng", false),
                (TEXT_TRACK + 3, "fra", true)
            ]
        );
        assert_eq!(source(&run.player, "sub"), None);

        // Paused inside the two-line dialog: English, off, and French again.
        let english = (TEXT_TRACK + 2).to_string();
        assert_eq!(run.bluray.choose_track(&run.player, "sid", &english), "no");
        let (_, _, frame, snapshot) = run
            .wait(|segment, _, frame, snapshot| {
                let line = yellow_extent(frame);
                segment == extras
                    && line.1 > line.0
                    && line.1 - line.0 + 10 < french_line.1 - french_line.0
                    && snapshot
                        .tracks
                        .iter()
                        .any(|track| track.id == TEXT_TRACK + 2 && track.selected)
            })
            .context("English")?;
        if let Some(output) = &output {
            save_frame(&frame, &output.join("textst-libmpv-eng.png"))?;
        }
        let paused_at = snapshot.position;
        assert_eq!(run.bluray.choose_track(&run.player, "sid", "no"), "no");
        run.wait(|segment, _, frame, snapshot| {
            segment == extras
                && text_pixels(frame) == 0
                && snapshot
                    .tracks
                    .iter()
                    .all(|track| !track.selected || track.kind != "sub")
        })
        .context("off")?;
        let french = (TEXT_TRACK + 3).to_string();
        run.bluray.choose_track(&run.player, "sid", &french);
        let (_, _, _, snapshot) = run
            .wait(|segment, _, frame, _| segment == extras && yellow_extent(frame) == french_line)
            .context("French again")?;
        assert!(
            (snapshot.position - paused_at).abs() < 0.05,
            "still paused in the same dialog: {} and {paused_at}",
            snapshot.position
        );
        println!(
            "libmpv: Flick drew the disc's French text subtitles over Extras; its list showed \
             the PG track and text streams eng and fra; English, off, and French again showed \
             in the next frame while paused at {paused_at:.2} s"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires libbluray, its Java classes, Java, libmpv and FLICK_TEST_BLURAY_BDJ"]
    fn real_bluray_libmpv_composites_the_bdj_menu() -> Result<()> {
        let disc = Arc::new(bdj_fixture().map_err(|error| anyhow::anyhow!("{error:?}"))?);
        let mut run = harness(disc.clone())?;
        let output = std::env::var_os("FLICK_TEST_BLURAY_PICTURES").map(PathBuf::from);
        if let Some(output) = &output {
            std::fs::create_dir_all(output)?;
        }
        // The Java menu's yellow Play button and grey Extras button.
        let fill = |frame: &VideoFrame, x: u32| color(frame, x, 700);
        let yellow = |[r, g, b]: [u8; 3]| r > 240 && (185..220).contains(&g) && b < 60;
        let grey =
            |[r, g, b]: [u8; 3]| (140..165).contains(&r) && (150..175).contains(&g) && b > 160;
        let (menu, view, frame, snapshot) = run
            .wait(|_, view, frame, _| {
                view.info.menu && yellow(fill(frame, 400)) && grey(fill(frame, 1300))
            })
            .context("the BD-J menu in the frame")?;
        assert!(view.info.bdj());
        assert_eq!(snapshot.duration, 0., "a menu shows no timeline");
        if let Some(output) = &output {
            save_frame(&frame, &output.join("bdj-menu.png"))?;
        }
        // The pointer through the window's letterbox: Extras.
        let osd = view.osd.context("Missing OSD geometry")?;
        let (x, y) = osd
            .dvd_point(
                1300. / 1920.,
                0.5 + 0.75 * (700. / 1080. - 0.5),
                (1920, 1080),
            )
            .context("Extras outside the video")?;
        disc.button(ButtonInput::Hover(x as u16, y as u16));
        run.wait(|segment, _, frame, _| segment == menu && yellow(fill(frame, 1300)))
            .context("hover Extras")?;
        disc.button(ButtonInput::Activate);
        let (_, view, frame, snapshot) = run
            .wait(|segment, view, _, snapshot| {
                segment != menu && !view.info.menu && snapshot.position >= 0.5
            })
            .context("Extras playing")?;
        assert!(
            !yellow(fill(&frame, 1300)) && !grey(fill(&frame, 400)),
            "the menu is gone"
        );
        assert_eq!(snapshot.duration, 4.);
        assert!(view.info.bdj() && !view.info.interactive());
        if let Some(output) = &output {
            save_frame(&frame, &output.join("bdj-extras.png"))?;
        }
        println!(
            "libmpv: the BD-J menu composited over playlist 0; the pointer chose Extras and \
             Return played it with a 4 s timeline"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires libbluray, libmpv, FLICK_TEST_BLURAY_BDJ, and JAVA_HOME pointing nowhere"]
    fn real_bluray_bdj_without_java_plays_the_main_title() -> Result<()> {
        let java = std::env::var_os("JAVA_HOME").map(PathBuf::from);
        ensure!(
            java.as_ref().is_some_and(|java| !java.exists()),
            "Run with JAVA_HOME set to a folder that doesn't exist"
        );
        // libbluray finds no Java, so Flick doesn't run the menus...
        match bdj_fixture() {
            Err(bluray_nav::OpenError::NeedsJava) => {}
            other => anyhow::bail!("expected NeedsJava, got {:?}", other.map(|_| ())),
        }
        // ...and plays the main title through libmpv's own Blu-ray input,
        // as the app does after its notice.
        let device = std::env::var("FLICK_TEST_BLURAY_BDJ")?;
        let player = Player::new()?;
        player.set_property("bluray-device", &device)?;
        player.load("bd://")?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            for event in player.poll_events() {
                if let PlayerEvent::Failed(error) = event {
                    anyhow::bail!("{error}");
                }
            }
            let snapshot = player.cached_snapshot();
            let frame = player.render(800, 600)?;
            if snapshot.position >= 0.5 && frame.as_ref().is_some_and(|frame| frame.picture) {
                ensure!(
                    (snapshot.duration - 4.).abs() < 0.1,
                    "a four-second title, not the menu: {}",
                    snapshot.duration
                );
                println!(
                    "BD-J without Java: NeedsJava; libmpv played a {} s title",
                    snapshot.duration
                );
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "The main title didn't play");
            thread::sleep(Duration::from_millis(10));
        }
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
