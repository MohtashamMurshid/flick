//! Text and a logo over the video, as VLC's Marquee and Logo: libmpv's
//! own OSD overlays (`osd-overlay` with ASS text, `overlay-add` with a
//! BGRA image), drawn by libmpv into the picture on either renderer.
//! The marquee takes VLC's placeholders: `$t` the title, `$T` the time,
//! `$D` the duration, and `$H` the clock.

use super::{
    chrome_ui::{group, row, section_title},
    *,
};
use crate::i18n::{tr, trf};
use crate::player_prefs::Corner;
use gpui::AnyElement;

/// libmpv overlay ids; any small numbers of Flick's own.
const MARQUEE: &str = "7";
const LOGO: &str = "1";
/// The logo's width as a share of the video area's.
const LOGO_WIDTH: f32 = 0.12;

/// What was sent last, so only changes reach libmpv.
#[derive(Default)]
pub struct Overlays {
    marquee: String,
    logo: Option<(PathBuf, Corner, u32, (u32, u32))>,
    /// Each logo goes to a new file: libmpv maps the file it is given, and
    /// rewriting one it still reads could crash it.
    logo_file: Option<PathBuf>,
    logo_count: u64,
}

impl Overlays {
    fn replace_logo_file(&mut self, next: Option<PathBuf>) {
        if let Some(old) = std::mem::replace(&mut self.logo_file, next) {
            let _ = std::fs::remove_file(old);
        }
    }
}

/// Logo opacities Settings offers, in percent.
const OPACITIES: [(u32, &str); 4] = [(30, "30%"), (50, "50%"), (80, "80%"), (100, "100%")];

/// The marquee with its placeholders filled in.
pub fn marquee_text(template: &str, title: &str, position: f64, duration: f64) -> String {
    let clock = {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        // Local time is not in std; libc gives the offset.
        let offset = local_offset(seconds as i64);
        let local = (seconds as i64 + offset).rem_euclid(86_400);
        format!("{:02}:{:02}", local / 3600, (local % 3600) / 60)
    };
    template
        .replace("$t", title)
        .replace("$T", &format_time(position))
        .replace("$D", &format_time(duration))
        .replace("$H", &clock)
}

#[cfg(unix)]
fn local_offset(seconds: i64) -> i64 {
    // SAFETY: localtime_r fills the struct it is given.
    unsafe {
        let time = seconds as libc::time_t;
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut parts).is_null() {
            return 0;
        }
        parts.tm_gmtoff
    }
}

#[cfg(not(unix))]
fn local_offset(_seconds: i64) -> i64 {
    0
}

/// ASS for the marquee in a 720-high space `width` wide, in `corner`,
/// clear of the title bar and the controls. Braces and backslashes, which
/// are ASS markup, are dropped from the text.
pub fn marquee_ass(text: &str, corner: Corner, width: u32) -> String {
    let text: String = text
        .chars()
        .filter(|c| !matches!(c, '{' | '}' | '\\'))
        .collect();
    let (align, x, y) = match corner {
        Corner::TopLeft => (7, 32, 64),
        Corner::TopRight => (9, width.saturating_sub(32), 64),
        Corner::BottomLeft => (1, 32, 600),
        Corner::BottomRight => (3, width.saturating_sub(32), 600),
        Corner::Center => (5, width / 2, 360),
    };
    format!("{{\\an{align}\\pos({x},{y})\\fs30\\bord2\\shad1\\1c&HFFFFFF&\\3c&H000000&}}{text}")
}

/// Where the logo's top-left corner goes for `corner`, in pixels of an
/// OSD `osd` big, for a logo `logo` big.
pub fn logo_position(corner: Corner, osd: (u32, u32), logo: (u32, u32)) -> (u32, u32) {
    let margin = osd.1 / 20;
    let right = osd.0.saturating_sub(logo.0 + margin);
    let bottom = osd.1.saturating_sub(logo.1 + margin * 3);
    match corner {
        Corner::TopLeft => (margin, margin * 2),
        Corner::TopRight => (right, margin * 2),
        Corner::BottomLeft => (margin, bottom),
        Corner::BottomRight => (right, bottom),
        Corner::Center => (
            osd.0.saturating_sub(logo.0) / 2,
            osd.1.saturating_sub(logo.1) / 2,
        ),
    }
}

/// The logo at `width` pixels wide as premultiplied BGRA, libmpv's
/// overlay format, with `opacity` percent.
fn logo_pixels(
    path: &std::path::Path,
    width: u32,
    opacity: u32,
) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    let image = image::open(path)?.to_rgba8();
    let width = width.clamp(16, image.width().max(16));
    let height = ((image.height() as f32 * width as f32 / image.width().max(1) as f32).round()
        as u32)
        .max(1);
    let image =
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle);
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        let a = u32::from(a) * opacity.min(100) / 100;
        let premultiply = |c: u8| (u32::from(c) * a / 255) as u8;
        bytes.extend_from_slice(&[premultiply(b), premultiply(g), premultiply(r), a as u8]);
    }
    Ok((width, height, bytes))
}

impl Flick {
    /// Sends the marquee and logo to libmpv when they change: text once a
    /// second at most, the logo when its file, place, or the video area's
    /// size changes. `osd` is the video area's size in pixels.
    pub(super) fn follow_overlays_on_video(&mut self, osd: (u32, u32), cx: &mut Context<Self>) {
        if !self.file_loaded || osd.0 == 0 || osd.1 == 0 {
            return;
        }
        let player = self.store.data.player.clone();
        let width = (720. * osd.0 as f32 / osd.1 as f32).round() as u32;
        let marquee = if player.marquee.trim().is_empty() {
            String::new()
        } else {
            let title = self.source().map(Source::title).unwrap_or_default();
            let text = marquee_text(
                &player.marquee,
                &title,
                self.snapshot.position,
                self.snapshot.duration,
            );
            marquee_ass(&text, player.marquee_corner, width)
        };
        if marquee != self.video_overlays.marquee {
            if marquee.is_empty() {
                self.command(&["osd-overlay", MARQUEE, "none", ""], cx);
            } else {
                self.command(
                    &[
                        "osd-overlay",
                        MARQUEE,
                        "ass-events",
                        &marquee,
                        &width.to_string(),
                        "720",
                    ],
                    cx,
                );
            }
            self.video_overlays.marquee = marquee;
        }
        let wanted = player
            .logo
            .clone()
            .map(|path| (path, player.logo_corner, player.logo_opacity, osd));
        if wanted == self.video_overlays.logo {
            return;
        }
        self.video_overlays.logo = wanted.clone();
        let Some((path, corner, opacity, osd)) = wanted else {
            self.command(&["overlay-remove", LOGO], cx);
            self.video_overlays.replace_logo_file(None);
            return;
        };
        let target = (osd.0 as f32 * LOGO_WIDTH).round() as u32;
        match logo_pixels(&path, target, opacity) {
            Ok((width, height, bytes)) => {
                self.video_overlays.logo_count += 1;
                let file = std::env::temp_dir().join(format!(
                    "flick-logo-{}-{}.bgra",
                    std::process::id(),
                    self.video_overlays.logo_count
                ));
                if let Err(error) = std::fs::write(&file, &bytes) {
                    self.error = Some(trf("Could not prepare the logo. {0}", &[&error]));
                    return;
                }
                self.video_overlays.replace_logo_file(Some(file.clone()));
                let (x, y) = logo_position(corner, osd, (width, height));
                let Some(file) = file.to_str() else {
                    return;
                };
                self.command(
                    &[
                        "overlay-add",
                        LOGO,
                        &x.to_string(),
                        &y.to_string(),
                        file,
                        "0",
                        "bgra",
                        &width.to_string(),
                        &height.to_string(),
                        &(width * 4).to_string(),
                    ],
                    cx,
                );
            }
            Err(error) => {
                self.error = Some(trf(
                    "Could not read the logo image. {0}",
                    &[&format_args!("{:#}", error)],
                ))
            }
        }
    }

    /// Settings › Overlays: VLC's Marquee and Logo.
    pub(super) fn overlay_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let player = &self.store.data.player;
        let corners: Vec<(Corner, &'static str)> = Corner::ALL
            .into_iter()
            .map(|corner| (corner, corner.label()))
            .collect();
        let mut rows: Vec<AnyElement> = vec![
            row(
                &t,
                Some("captions"),
                tr("Text over the video"),
                Some(tr("$t is the title, $T the time, $D the duration, $H the clock").into()),
                div()
                    .w(px(280.))
                    .child(self.text_field(&self.preference_fields.marquee, cx)),
            )
            .into_any_element(),
        ];
        // Where the text goes matters once there is text.
        if !player.marquee.trim().is_empty() {
            rows.push(
                row(
                    &t,
                    None,
                    tr("Text position"),
                    None,
                    self.choice_select(
                        "marquee-corner",
                        tr("Text position"),
                        &corners,
                        player.marquee_corner,
                        cx,
                        |this, corner, _, cx| this.set_player(|p| p.marquee_corner = corner, cx),
                    ),
                )
                .into_any_element(),
            );
        }
        let logo_detail = match &player.logo {
            Some(path) => path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            None => tr("An image over every video, such as a channel logo").to_owned(),
        };
        let mut logo_buttons = h_flex().gap_2();
        if player.logo.is_some() {
            logo_buttons = logo_buttons.child(self.button(
                "logo-remove",
                Some("x"),
                tr("Remove"),
                false,
                cx,
                |this, _, cx| this.set_player(|p| p.logo = None, cx),
            ));
        }
        logo_buttons = logo_buttons.child(self.button(
            "logo-choose",
            Some("folder-open"),
            tr("Choose…"),
            false,
            cx,
            |this, window, cx| this.choose_logo(window, cx),
        ));
        rows.push(
            row(
                &t,
                Some("palette"),
                tr("Logo"),
                Some(logo_detail.into()),
                logo_buttons,
            )
            .into_any_element(),
        );
        if player.logo.is_some() {
            rows.push(
                row(
                    &t,
                    None,
                    tr("Logo position"),
                    None,
                    self.choice_select(
                        "logo-corner",
                        tr("Logo position"),
                        &corners,
                        player.logo_corner,
                        cx,
                        |this, corner, _, cx| this.set_player(|p| p.logo_corner = corner, cx),
                    ),
                )
                .into_any_element(),
            );
            rows.push(
                row(
                    &t,
                    None,
                    tr("Logo opacity"),
                    None,
                    self.segmented(
                        "logo-opacity",
                        &OPACITIES,
                        player.logo_opacity,
                        cx,
                        |this, opacity, _, cx| this.set_player(|p| p.logo_opacity = opacity, cx),
                    ),
                )
                .into_any_element(),
            );
        }
        v_flex()
            .child(section_title(&t, tr("Overlays")))
            .child(group(&t, rows))
    }

    /// Asks for a logo image to show over videos.
    pub(super) fn choose_logo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choose a logo image").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.set_player(|p| p.logo = Some(path), cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_fill_in_and_markup_is_dropped() {
        let text = marquee_text("$t · $T / $D", "Sintel", 75., 888.);
        assert_eq!(text, "Sintel · 1:15 / 14:48");
        assert_eq!(marquee_text("$H", "", 0., 0.).len(), 5);
        let ass = marquee_ass("A {b} c\\N", Corner::TopRight, 1280);
        assert!(ass.starts_with("{\\an9\\pos(1248,64)"));
        assert!(ass.ends_with("A b cN"));
    }

    #[test]
    fn the_logo_sits_in_its_corner_inside_the_picture() {
        let osd = (1920, 1080);
        let logo = (230, 100);
        assert_eq!(logo_position(Corner::TopLeft, osd, logo), (54, 108));
        let (x, y) = logo_position(Corner::BottomRight, osd, logo);
        assert!(x + logo.0 <= osd.0 && y + logo.1 <= osd.1);
        assert_eq!(logo_position(Corner::Center, osd, logo), (845, 490));
    }

    #[test]
    fn logos_are_premultiplied_bgra_at_the_asked_width() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("logo.png");
        image::RgbaImage::from_pixel(100, 50, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let (width, height, bytes) = logo_pixels(&path, 40, 50).unwrap();
        assert_eq!((width, height), (40, 20));
        assert_eq!(bytes.len(), 40 * 20 * 4);
        // Red at half opacity, premultiplied: B, G, R, A.
        assert_eq!(&bytes[..4], &[0, 0, 127, 127]);
    }
}
