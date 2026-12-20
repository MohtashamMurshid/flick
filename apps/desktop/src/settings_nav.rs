//! Settings' categories, which take over the sidebar while Settings is
//! open, the folded parts of a category, and finding a setting by name
//! from the toolbar's search field.

use super::{
    chrome_ui::{group, row, section_title},
    *,
};
use crate::i18n::tr;
use crate::shortcuts::Shortcut;
use crate::store::Settings;
use gpui::{AnyElement, FontWeight};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsSection {
    #[default]
    General,
    Appearance,
    Accessibility,
    Playback,
    Audio,
    Subtitles,
    Sharing,
    /// The Keyboard Shortcuts page, listed with the categories.
    Shortcuts,
    Advanced,
}

impl SettingsSection {
    pub(super) const ALL: [Self; 9] = [
        Self::General,
        Self::Appearance,
        Self::Accessibility,
        Self::Playback,
        Self::Audio,
        Self::Subtitles,
        Self::Sharing,
        Self::Shortcuts,
        Self::Advanced,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::General => tr("General"),
            Self::Appearance => tr("Appearance"),
            Self::Accessibility => tr("Accessibility"),
            Self::Playback => tr("Playback"),
            Self::Audio => tr("Audio"),
            Self::Subtitles => tr("Subtitles"),
            Self::Sharing => tr("Sharing & Remote"),
            Self::Shortcuts => tr("Keyboard Shortcuts"),
            Self::Advanced => tr("Advanced"),
        }
    }

    pub(super) fn icon(self) -> &'static str {
        match self {
            Self::General => "sliders",
            Self::Appearance => "palette",
            Self::Accessibility => "eye-off",
            Self::Playback => "play",
            Self::Audio => "volume-2",
            Self::Subtitles => "captions",
            Self::Sharing => "share-2",
            Self::Shortcuts => "keyboard",
            Self::Advanced => "monitor",
        }
    }
}

/// A folded part of a category, closed until opened.
pub(super) const MORE_STYLES: &str = "more-styles";
pub(super) const MORE_PLAYBACK: &str = "more-playback";
pub(super) const OLDER_SUBTITLES: &str = "older-subtitles";

/// A setting the toolbar's search can find: where it is and how it reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SettingHit {
    pub(super) section: SettingsSection,
    pub(super) title: &'static str,
    pub(super) detail: &'static str,
    /// The folded part it sits in, opened when it is chosen.
    pub(super) fold: Option<&'static str>,
}

/// Every setting the search finds, in the order the categories show them.
/// Settings that only exist on some systems are listed only there, and
/// those shown only while another is on only while it is.
fn settings_index(settings: &Settings) -> Vec<SettingHit> {
    use SettingsSection::*;
    let hit = |section, title, detail, fold| SettingHit {
        section,
        title,
        detail,
        fold,
    };
    let mac = cfg!(target_os = "macos");
    let mut hits = vec![
        hit(General, tr("Language"), "", None),
        hit(General, tr("Check for updates"), "", None),
        hit(
            General,
            tr("Set up Flick again"),
            tr(
                "Choose where your videos are, whether to share this library, and where downloads go",
            ),
            None,
        ),
        hit(
            Appearance,
            tr("Match System"),
            tr(
                "The interface style changes window chrome, controls, typography, and the player for each platform.",
            ),
            None,
        ),
        hit(
            Appearance,
            tr("More styles"),
            "Cloudflare, Vercel, Linear, PostHog",
            Some(MORE_STYLES),
        ),
        hit(
            Appearance,
            tr("Color scheme"),
            tr("Auto follows your system setting"),
            None,
        ),
        hit(Appearance, tr("Accent color"), "", None),
        hit(Accessibility, tr("Text size"), "", None),
        hit(
            Accessibility,
            tr("Contrast"),
            tr("Auto follows your system's increased-contrast setting"),
            None,
        ),
        hit(
            Accessibility,
            tr("Reduce motion"),
            tr("Shows player controls without fades. Auto follows your system"),
            None,
        ),
        hit(
            Accessibility,
            tr("Show button labels"),
            tr("Toolbar buttons show text as well as icons"),
            None,
        ),
        hit(
            Playback,
            tr("Hide controls while playing"),
            tr("After 2.5 seconds without pointer movement"),
            None,
        ),
        hit(
            Playback,
            tr("Play the next video automatically"),
            tr("The next episode or queued video starts after an 8-second countdown"),
            None,
        ),
        hit(
            Playback,
            tr("Queue the rest of the folder"),
            tr("A video outside a show plays on into the next one in its folder"),
            None,
        ),
        hit(Playback, tr("Arrow keys seek"), "", None),
        hit(
            Playback,
            tr("Player controls"),
            tr("Match Style uses the controls of the interface style"),
            None,
        ),
    ];
    if !cfg!(target_os = "linux") {
        hits.push(hit(
            Playback,
            tr("Float on top while playing"),
            tr("The window stays above others until the video pauses or ends"),
            None,
        ));
    }
    hits.extend([
        hit(
            Playback,
            tr("Show screenshot button"),
            tr("A camera button in the player controls saves the frame"),
            None,
        ),
        hit(Playback, tr("Format"), tr("Screenshots"), None),
        hit(Playback, tr("Include subtitles"), tr("Screenshots"), None),
        hit(Playback, tr("Folder"), tr("Screenshots"), None),
        hit(
            Playback,
            tr("Exact seeking"),
            tr("Off jumps to the nearest keyframe, which is faster on large files"),
            Some(MORE_PLAYBACK),
        ),
    ]);
    if mac {
        hits.extend([
            hit(
                Playback,
                tr("Play with macOS's video engine when possible"),
                "",
                Some(MORE_PLAYBACK),
            ),
            hit(
                Playback,
                tr("Control playback from any app"),
                "",
                Some(MORE_PLAYBACK),
            ),
            hit(
                Playback,
                tr("High-quality scaling"),
                "",
                Some(MORE_PLAYBACK),
            ),
        ]);
    }
    hits.extend([
        hit(
            Audio,
            tr("Maximum volume"),
            tr("Above 100% amplifies quiet videos and can distort loud ones"),
            None,
        ),
        hit(
            Audio,
            "ReplayGain",
            tr("Evens out loudness using the file's ReplayGain tags"),
            None,
        ),
        hit(
            Audio,
            tr("Output channels"),
            tr("Stereo or Mono mixes surround sound down; Auto follows the device"),
            None,
        ),
        hit(
            Audio,
            tr("Pass surround sound through"),
            tr("Sends Dolby and DTS untouched to a receiver over HDMI or optical, which decodes them"),
            None,
        ),
    ]);
    if mac {
        hits.push(hit(
            Audio,
            tr("Spatial Audio"),
            tr("Plays through AVFoundation, for Spatial Audio with AirPods"),
            None,
        ));
    }
    hits.extend([
        hit(Subtitles, tr("Size"), tr("Subtitles"), None),
        hit(Subtitles, tr("Color"), tr("Subtitles"), None),
        hit(
            Subtitles,
            tr("Background"),
            tr("Box draws a dark background behind each line"),
            None,
        ),
        hit(Subtitles, tr("Outline"), tr("Subtitles"), None),
        hit(Subtitles, tr("Shadow"), tr("Subtitles"), None),
        hit(
            Subtitles,
            tr("Position"),
            tr("Subtitles still move above visible controls"),
            None,
        ),
        hit(
            Subtitles,
            tr("Font"),
            tr("A font family for plain subtitles; press Return to apply"),
            None,
        ),
        hit(Subtitles, tr("Subtitle languages"), "", None),
        hit(
            Subtitles,
            tr("OpenSubtitles API key"),
            tr("Create a free key at opensubtitles.com to search from the player"),
            None,
        ),
        hit(
            Subtitles,
            tr("Restyle styled subtitles"),
            tr("Use these settings for ASS subtitles with their own fonts and colors"),
            Some(OLDER_SUBTITLES),
        ),
        hit(
            Subtitles,
            tr("Text encoding"),
            tr("For older subtitle files, such as cp1256 or big5; empty detects it"),
            Some(OLDER_SUBTITLES),
        ),
        hit(
            Sharing,
            tr("Remote Libraries"),
            tr("Watch videos stored on another Flick in your Tailscale network."),
            None,
        ),
        hit(
            Sharing,
            tr("Share my library on Tailscale"),
            tr("Other Flicks on your tailnet can play this library at full quality"),
            None,
        ),
    ]);
    // These show while the library is shared.
    if settings.remote.serve {
        if mac {
            hits.push(hit(
                Sharing,
                tr("Keep this Mac awake while sharing"),
                "",
                None,
            ));
        }
        hits.push(hit(Sharing, tr("Allow browsers"), "", None));
    }
    hits.extend([
        hit(
            Sharing,
            tr("Add a remote library"),
            tr("Find a Flick on your Tailscale network, or paste its pairing string"),
            None,
        ),
        hit(
            Sharing,
            if mac {
                tr("Let paired Flicks download to this Mac")
            } else {
                tr("Let paired Flicks download to this computer")
            },
            tr("Paired Flicks can start torrents, link downloads, and shares on this computer"),
            None,
        ),
    ]);
    // The paired-download folders show while that switch is on.
    if settings.remote.allow_downloads {
        hits.extend([
            hit(Sharing, tr("Downloads folder"), "", None),
            hit(
                Sharing,
                tr("Folders others may seed from"),
                tr("Paired Flicks can share only files inside these folders"),
                None,
            ),
        ]);
    }
    hits.extend([
        hit(
            Sharing,
            tr("Keep sharing completed downloads"),
            tr("When off, completed downloads pause. Explicit shares keep sharing. Transfers stop when Flick closes."),
            None,
        ),
        hit(Sharing, tr("Download limit"), tr("Transfers"), None),
        hit(Sharing, tr("Upload limit"), tr("Transfers"), None),
        hit(
            Sharing,
            tr("Control from a phone"),
            tr("Open the address in a browser on the same network, or add it to a VLC remote app"),
            None,
        ),
        hit(Advanced, tr("Text over the video"), tr("Overlays"), None),
    ]);
    // Where the text goes shows once there is text.
    if !settings.player.marquee.trim().is_empty() {
        hits.push(hit(Advanced, tr("Text position"), tr("Overlays"), None));
    }
    hits.push(hit(
        Advanced,
        tr("Logo"),
        tr("An image over every video, such as a channel logo"),
        None,
    ));
    // And the logo's place and opacity once there is a logo.
    if settings.player.logo.is_some() {
        hits.extend([
            hit(Advanced, tr("Logo position"), tr("Overlays"), None),
            hit(Advanced, tr("Logo opacity"), tr("Overlays"), None),
        ]);
    }
    hits.extend([
        hit(Advanced, tr("Video filters"), "", None),
        hit(Advanced, tr("Audio filters"), "", None),
        hit(Advanced, tr("mpv options"), "", None),
        hit(
            Advanced,
            tr("Log file"),
            tr("Flick's and libmpv's messages, for reporting a problem"),
            None,
        ),
        hit(Advanced, tr("mpv scripts"), "", None),
        hit(Advanced, tr("Control by other programs"), "", None),
    ]);
    hits.push(hit(
        Shortcuts,
        tr("Keys like"),
        tr("Replaces every player key with that player's; change any afterwards"),
        None,
    ));
    hits.extend(
        Shortcut::ALL
            .into_iter()
            .map(|shortcut| hit(Shortcuts, shortcut.label(), "", None)),
    );
    hits
}

/// The setting titled `title`, as the search would find it.
pub(super) fn setting_titled(title: &str, settings: &Settings) -> Option<SettingHit> {
    settings_index(settings)
        .into_iter()
        .find(|hit| hit.title == title)
}

/// The settings whose name or description has `query` in it, grouped by
/// category in sidebar order. Names that start with it come first in each.
pub(super) fn search_settings(query: &str, settings: &Settings) -> Vec<SettingHit> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let rank = |hit: &SettingHit| {
        let title = hit.title.to_lowercase();
        if title.starts_with(&query) {
            Some(0)
        } else if title
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(&query))
        {
            Some(1)
        } else if title.contains(&query) {
            Some(2)
        } else if hit.detail.to_lowercase().contains(&query) {
            Some(3)
        } else {
            None
        }
    };
    let mut hits: Vec<(usize, u8, usize, SettingHit)> = settings_index(settings)
        .into_iter()
        .enumerate()
        .filter_map(|(order, hit)| {
            let section = SettingsSection::ALL
                .iter()
                .position(|section| *section == hit.section)?;
            Some((section, rank(&hit)?, order, hit))
        })
        .collect();
    hits.sort_by_key(|&(section, rank, order, _)| (section, rank, order));
    hits.into_iter().map(|(.., hit)| hit).collect()
}

impl Flick {
    /// Settings fills the window: its categories replace the library in the
    /// sidebar, and the toolbar's search finds settings.
    pub(super) fn settings_mode(&self) -> bool {
        self.view == View::Library
            && matches!(self.page, Page::Settings | Page::Shortcuts | Page::Messages)
    }

    /// The category shown, or the one the page belongs to.
    pub(super) fn current_settings_section(&self) -> SettingsSection {
        match self.page {
            Page::Shortcuts => SettingsSection::Shortcuts,
            Page::Messages => SettingsSection::Advanced,
            _ => self.settings_section,
        }
    }

    /// The page's heading: a category's name in Settings, or Search while
    /// the toolbar's search lists settings.
    pub(super) fn page_heading(&self, cx: &App) -> &'static str {
        match self.page {
            _ if self.settings_searching(cx) => tr("Search"),
            Page::Settings => self.settings_section.title(),
            page => page.title(),
        }
    }

    /// Whether Settings lists what the toolbar's search finds in place of
    /// the page: the search has text, on any page of Settings.
    pub(super) fn settings_searching(&self, cx: &App) -> bool {
        self.settings_mode() && !self.settings_search.read(cx).value().trim().is_empty()
    }

    pub(super) fn show_settings_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_settings_search(cx);
        self.settings_reveal = None;
        if section == SettingsSection::Shortcuts {
            self.show_page(Page::Shortcuts, window, cx);
            return;
        }
        if self.page == Page::Settings && self.settings_section != section {
            self.scroll_page_to_top();
        }
        self.settings_section = section;
        self.show_page(Page::Settings, window, cx);
    }

    /// Leaves Settings for the library page that was open before it.
    pub(super) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_settings_search(cx);
        self.show_page(self.library_page, window, cx);
    }

    /// Clears the search. The page its results scrolled goes back to its
    /// top, as a page opened afresh does.
    pub(super) fn clear_settings_search(&mut self, cx: &mut Context<Self>) {
        if self.settings_search.read(cx).value().is_empty() {
            return;
        }
        self.settings_search
            .update(cx, |field, cx| field.set_value("", cx));
        self.scroll_page_to_top();
    }

    /// The sidebar's rows in Settings: back to the library, then each
    /// category.
    pub(super) fn settings_nav(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        // Search results belong to no one category.
        let current = (!self.settings_searching(cx)).then(|| self.current_settings_section());
        let back = self.nav_row(
            ElementId::from("nav-settings-back"),
            tr("Library"),
            "arrow-left",
            None,
            None,
            cx,
            |this, window, cx| this.leave_settings(window, cx),
        );
        std::iter::once(back.into_any_element())
            .chain(SettingsSection::ALL.into_iter().map(|section| {
                self.nav_row(
                    ElementId::from(SharedString::from(format!("nav-settings-{section:?}"))),
                    section.title(),
                    section.icon(),
                    None,
                    Some(Some(section) == current),
                    cx,
                    move |this, window, cx| this.show_settings_section(section, window, cx),
                )
                .into_any_element()
            }))
            .collect()
    }

    /// A folded part of a category: a heading that opens and closes it,
    /// and `content` while it is open.
    pub(super) fn fold(
        &self,
        id: &'static str,
        label: &'static str,
        detail: Option<&'static str>,
        content: impl IntoElement,
        cx: &Context<Self>,
    ) -> Div {
        let t = cx.theme();
        let open = self.settings_folds.contains(id);
        let element_id = ElementId::from(id);
        let header = h_flex()
            .id(element_id.clone())
            .relative()
            .children(super::chrome_ui::reveal_marker(label))
            .gap_1p5()
            .px_1()
            .py_1()
            .rounded(px(t.radius))
            .cursor_pointer()
            .text_color(t.muted)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.opacity(0.8))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                A11y::new(element_id.clone(), A11yRole::Button, label)
                    .expanded(open)
                    .focus(self.control_handle(&element_id, cx)),
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !this.settings_folds.remove(id) {
                        this.settings_folds.insert(id);
                    }
                    cx.notify();
                }),
            )
            .child(if open {
                icon("chevron-down", 14., t.muted)
            } else {
                sideways(icon("chevron-down", 14., t.muted))
            })
            .child(t.case(label))
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_size(t.font(t.text_size - 1.5))
                        .child(format!("· {detail}")),
                )
            });
        v_flex()
            .mt_4()
            .child(h_flex().child(self.focusable(
                header,
                &element_id,
                None,
                t.radius,
                (0., 0.),
                cx,
            )))
            .when(open, |d| d.child(div().mt_2().child(content)))
    }

    /// What the toolbar's search found, by category. Choosing one opens its
    /// category, unfolded where it sits.
    pub(super) fn settings_results(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let query = self.settings_search.read(cx).value().to_owned();
        let hits = search_settings(&query, &self.store.data);
        let mut page = v_flex().w_full().max_w(px(760.));
        if hits.is_empty() {
            return page.child(
                div()
                    .py_8()
                    .text_center()
                    .text_color(t.muted)
                    .child(tr("No matching settings")),
            );
        }
        let mut index = 0;
        for section in SettingsSection::ALL {
            let rows: Vec<AnyElement> = hits
                .iter()
                .filter(|hit| hit.section == section)
                .map(|&hit| {
                    index += 1;
                    self.settings_hit(index, hit, cx)
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            page = page
                .when(index > rows.len(), |d| d.child(div().h(px(16.))))
                .child(section_title(&t, section.title()))
                .child(group(&t, rows));
        }
        page
    }

    fn settings_hit(&self, index: usize, hit: SettingHit, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let id = ElementId::from(("settings-hit", index));
        let detail = (!hit.detail.is_empty()).then(|| SharedString::from(hit.detail));
        let el = div()
            .id(id.clone())
            .relative()
            .cursor_pointer()
            .hover(|s| s.bg(t.selection))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Button, hit.title)
                    .help(hit.detail)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_setting(hit, window, cx)
                }),
            )
            .child(row(
                t,
                None,
                hit.title,
                detail,
                sideways(icon("chevron-down", 14., t.muted)),
            ));
        self.focusable(el, &id, None, t.radius, (-2., -2.), cx)
            .into_any_element()
    }

    /// Opens the category a search result is in, unfolding its part.
    pub(super) fn open_setting(
        &mut self,
        hit: SettingHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_settings_search(cx);
        if let Some(fold) = hit.fold {
            self.settings_folds.insert(fold);
        }
        self.scroll_page_to_top();
        self.show_settings_section(hit.section, window, cx);
        self.settings_reveal = Some((hit.title, Rc::default()));
        // A result chosen from the keyboard had focus, and the results are
        // gone; keys from it would reach no handler. The search field stays.
        if !self.settings_search.read(cx).focused(window) {
            self.focus.focus(window);
        }
    }

    /// Builds a Settings page, noting where the row a search result opened
    /// is laid out.
    pub(super) fn revealing_setting<T>(&self, build: impl FnOnce() -> T) -> T {
        let target = self
            .settings_reveal
            .as_ref()
            .map(|(title, at)| (SharedString::from(*title), at.clone()));
        super::chrome_ui::revealing_row(target, build)
    }

    /// Once the page has been laid out with the row a search result opened,
    /// scrolls it so that row is a quarter of the way down, then forgets
    /// it. A result with no row of its own, such as a style tile, leaves
    /// the page at its top.
    pub(super) fn settings_reveal_scroll(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let (_, at) = self.settings_reveal.as_ref()?;
        let at = at.clone();
        let scroll = self.page_scroll().clone();
        let this = cx.weak_entity();
        Some(
            canvas(
                move |_, window, _| {
                    if let Some(row) = at.take() {
                        let view = scroll.bounds();
                        let offset = scroll.offset();
                        let lowest = -scroll.max_offset().height;
                        let above = view.size.height / 4.;
                        let y = (offset.y - (row.top() - view.top() - above)).clamp(lowest, px(0.));
                        scroll.set_offset(gpui::point(offset.x, y));
                    }
                    let this = this.clone();
                    window.on_next_frame(move |_, cx| {
                        this.update(cx, |this, cx| {
                            this.settings_reveal = None;
                            cx.notify();
                        })
                        .ok();
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
    }
}

/// A down chevron turned to point along the reading direction.
fn sideways(chevron: gpui::Svg) -> gpui::Svg {
    let quarter = std::f32::consts::FRAC_PI_2;
    let turn = if crate::i18n::right_to_left() {
        quarter
    } else {
        -quarter
    };
    chevron.with_transformation(gpui::Transformation::rotate(gpui::radians(turn)))
}

#[cfg(test)]
mod tests {
    use super::{SettingHit, SettingsSection};
    use crate::store::Settings;

    fn search_settings(query: &str) -> Vec<SettingHit> {
        super::search_settings(query, &Settings::default())
    }

    #[test]
    fn the_settings_search_finds_names_descriptions_and_shortcuts() {
        let hits = search_settings("subtitle");
        assert!(hits.iter().any(|hit| hit.title == "Subtitle languages"));
        // A description counts: "Box draws a dark background behind each line".
        assert!(!search_settings("dark background").is_empty());
        let mute = search_settings("mute");
        assert_eq!(
            mute.first().map(|hit| hit.section),
            Some(SettingsSection::Shortcuts)
        );
        assert!(search_settings("   ").is_empty());
        assert!(search_settings("klingon").is_empty());
    }

    #[test]
    fn results_follow_the_sidebar_and_put_name_matches_first() {
        let hits = search_settings("color");
        let sections: Vec<usize> = hits
            .iter()
            .map(|hit| {
                SettingsSection::ALL
                    .iter()
                    .position(|section| *section == hit.section)
                    .unwrap()
            })
            .collect();
        assert!(sections.windows(2).all(|pair| pair[0] <= pair[1]));
        let appearance: Vec<_> = hits
            .iter()
            .filter(|hit| hit.section == SettingsSection::Appearance)
            .map(|hit| hit.title)
            .collect();
        assert_eq!(appearance.first(), Some(&"Color scheme"));
    }

    #[test]
    fn the_search_finds_only_rows_that_are_showing() {
        let titles = |settings: &Settings| -> Vec<&str> {
            super::search_settings("sharing", settings)
                .into_iter()
                .map(|hit| hit.title)
                .collect()
        };
        let mut sharing = Settings::default();
        sharing.remote.serve = true;
        sharing.remote.allow_downloads = true;
        assert!(!titles(&Settings::default()).contains(&"Keep this Mac awake while sharing"));
        assert_eq!(
            titles(&sharing).contains(&"Keep this Mac awake while sharing"),
            cfg!(target_os = "macos")
        );
        let folder = |settings: &Settings| {
            super::search_settings("downloads folder", settings)
                .iter()
                .any(|hit| hit.title == "Downloads folder")
        };
        assert!(!folder(&Settings::default()));
        assert!(folder(&sharing));
        let browsers = |settings: &Settings| {
            super::search_settings("browsers", settings)
                .iter()
                .any(|hit| hit.title == "Allow browsers")
        };
        assert!(!browsers(&Settings::default()));
        assert!(browsers(&sharing));
        let overlays = |settings: &Settings| -> Vec<&str> {
            super::search_settings("position", settings)
                .into_iter()
                .map(|hit| hit.title)
                .collect()
        };
        let mut logo = Settings::default();
        logo.player.marquee = "Live".into();
        logo.player.logo = Some("logo.png".into());
        assert!(!overlays(&Settings::default()).contains(&"Text position"));
        assert!(overlays(&logo).contains(&"Text position"));
        assert!(overlays(&logo).contains(&"Logo position"));
        // The switch is found by the name it shows.
        assert_eq!(
            search_settings("share my library")
                .first()
                .map(|hit| hit.title),
            Some("Share my library on Tailscale")
        );
    }

    #[test]
    fn the_player_finds_the_api_key_where_settings_shows_it() {
        let key = super::setting_titled("OpenSubtitles API key", &Settings::default());
        assert_eq!(key.map(|hit| hit.section), Some(SettingsSection::Subtitles));
    }

    #[test]
    fn folded_settings_say_which_fold_holds_them() {
        let exact = search_settings("exact seeking");
        assert_eq!(
            exact.first().and_then(|hit| hit.fold),
            Some(super::MORE_PLAYBACK)
        );
        // The company styles are found by the fold's name or a company's.
        for query in ["more styles", "vercel"] {
            assert_eq!(
                search_settings(query).first().and_then(|hit| hit.fold),
                Some(super::MORE_STYLES)
            );
        }
    }
}
