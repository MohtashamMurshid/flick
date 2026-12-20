//! The Settings page: appearance, accessibility, playback, transfers, remote
//! libraries, subtitles, and setup, plus the Keyboard Shortcuts page.

use super::settings_nav::{MORE_PLAYBACK, MORE_STYLES, OLDER_SUBTITLES, SettingsSection};
use super::{
    chrome_ui::{group, notice, row, section_title},
    *,
};
use crate::i18n::{tr, trf};
use crate::player_prefs::{ControlsChoice, MAX_VOLUMES, ReplayGain, SEEK_STEPS, ScreenshotFormat};
use crate::{
    shortcuts::{Preset, Shortcut, display},
    theme::{
        ContrastChoice, Fonts, MotionChoice, SUBTITLE_POSITION, SUBTITLE_SCALE, SchemeChoice,
        StyleChoice, SubtitleBackground, TEXT_SCALE, accents, subtitle_colors, subtitle_outlines,
    },
};
use gpui::{AnyElement, FontWeight, Rgba, hsla, linear_color_stop, linear_gradient};

impl Flick {
    pub(super) fn settings_page(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let appearance = self.store.data.appearance.clone();
        let native = trf("{0} detected", &[&Style::native().label()]);
        let tiles = [
            (StyleChoice::System, tr("Match System"), native.as_str()),
            (StyleChoice::Mac, "macOS", "Liquid Glass"),
            (StyleChoice::Windows, "Windows 11", tr("Fluent with Mica")),
            (StyleChoice::Gnome, "GNOME", "libadwaita"),
        ];
        let company_tiles = [
            (StyleChoice::Cloudflare, "Cloudflare", "Kumo"),
            (StyleChoice::Vercel, "Vercel", "Geist"),
            (StyleChoice::Linear, "Linear", tr("Linear app")),
            (StyleChoice::PostHog, "PostHog", "Lemon UI"),
        ];
        let tile_row = |tiles: &[(StyleChoice, &'static str, &str)]| {
            let mut row = h_flex().flex_wrap().items_start().gap_4();
            for &(choice, label, detail) in tiles {
                row = row.child(self.style_tile(
                    choice,
                    label,
                    detail.to_owned(),
                    appearance.style == choice,
                    cx,
                ));
            }
            row
        };
        let platform_row = tile_row(&tiles);
        let company_row = tile_row(&company_tiles);
        let scheme = self.segmented(
            "scheme",
            &[
                (SchemeChoice::System, tr("Auto")),
                (SchemeChoice::Light, tr("Light")),
                (SchemeChoice::Dark, tr("Dark")),
            ],
            appearance.scheme,
            cx,
            |this, scheme, window, cx| this.set_appearance(|a| a.scheme = scheme, window, cx),
        );
        let style_accent = crate::theme::Theme::new(
            appearance.style.resolve(),
            t.dark,
            None,
            cx.global::<Fonts>(),
        )
        .accent;
        let mut dots = h_flex().gap_1p5();
        for (index, (name, color)) in std::iter::once((tr("Default"), None))
            .chain(accents().iter().map(|(name, color)| (*name, Some(*color))))
            .enumerate()
        {
            let selected = appearance.accent == color;
            let fill = color.map_or(style_accent, rgb);
            let id = ElementId::from(("accent", index));
            let dot = div()
                .id(id.clone())
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded_full()
                .border_2()
                .border_color(if selected { fill } else { rgba(0x00000000) })
                .cursor_pointer()
                .tooltip(move |_, cx| cx.new(|_| Hint(name.into())).into())
                .a11y_click(
                    A11y::new(id.clone(), A11yRole::Tab, name)
                        .selected(selected)
                        .focus(self.control_handle(&id, cx)),
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_appearance(|a| a.accent = color, window, cx)
                    }),
                )
                .child(
                    div()
                        .size(px(18.))
                        .rounded_full()
                        .bg(fill)
                        .border_1()
                        .border_color(rgba(0x00000026))
                        .when(color.is_none(), |d| {
                            d.flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(6.)).rounded_full().bg(rgb(0xffffff)))
                        }),
                );
            dots = dots.child(self.focusable(dot, &id, Some(name.into()), 13., (0., 0.), cx));
        }
        let autohide = self.switch(
            "autohide",
            tr("Hide controls while playing"),
            appearance.autohide_controls,
            cx,
            |this, window, cx| {
                this.set_appearance(|a| a.autohide_controls = !a.autohide_controls, window, cx)
            },
        );
        let autoplay = self.switch(
            "autoplay-next",
            tr("Play the next video automatically"),
            appearance.autoplay_next,
            cx,
            |this, window, cx| {
                this.set_appearance(|a| a.autoplay_next = !a.autoplay_next, window, cx)
            },
        );
        let percent = |value: f32| format!("{}%", (value * 100.).round());
        let text_size = h_flex()
            .gap_3()
            .child(
                div()
                    .min_w(t.font(44.))
                    .whitespace_nowrap()
                    .text_right()
                    .text_color(t.muted)
                    .child(percent(appearance.text_scale)),
            )
            .child(self.slider(
                "text-scale",
                tr("Text size"),
                appearance.text_scale,
                TEXT_SCALE,
                0.05,
                160.,
                cx,
                |this, value, window, cx| this.set_appearance(|a| a.text_scale = value, window, cx),
            ));
        let contrast = self.segmented(
            "contrast",
            &[
                (ContrastChoice::System, tr("Auto")),
                (ContrastChoice::Standard, tr("Standard")),
                (ContrastChoice::High, tr("High")),
            ],
            appearance.contrast,
            cx,
            |this, contrast, window, cx| this.set_appearance(|a| a.contrast = contrast, window, cx),
        );
        let motion = self.segmented(
            "motion",
            &[
                (MotionChoice::System, tr("Auto")),
                (MotionChoice::Reduced, tr("On")),
                (MotionChoice::Full, tr("Off")),
            ],
            appearance.motion,
            cx,
            |this, motion, window, cx| this.set_appearance(|a| a.motion = motion, window, cx),
        );
        let labels = self.switch(
            "show-labels",
            tr("Show button labels"),
            appearance.show_labels,
            cx,
            |this, window, cx| this.set_appearance(|a| a.show_labels = !a.show_labels, window, cx),
        );
        let subtitles = appearance.subtitles.clone();
        let subtitle_size = h_flex()
            .gap_3()
            .child(
                div()
                    .min_w(t.font(44.))
                    .whitespace_nowrap()
                    .text_right()
                    .text_color(t.muted)
                    .child(percent(subtitles.scale)),
            )
            .child(self.slider(
                "subtitle-scale",
                tr("Subtitle size"),
                subtitles.scale,
                SUBTITLE_SCALE,
                0.05,
                160.,
                cx,
                |this, value, window, cx| {
                    this.set_appearance(|a| a.subtitles.scale = value, window, cx)
                },
            ));
        let mut subtitle_color_dots = h_flex().gap_1p5();
        for (index, (name, color)) in subtitle_colors().into_iter().enumerate() {
            let id = ElementId::from(("subtitle-color", index));
            let dot = div()
                .id(id.clone())
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.))
                .rounded_full()
                .border_2()
                .border_color(if subtitles.color == color {
                    t.accent
                } else {
                    rgba(0x00000000)
                })
                .cursor_pointer()
                .tooltip(move |_, cx| cx.new(|_| Hint(name.into())).into())
                .a11y_click(
                    A11y::new(id.clone(), A11yRole::Tab, name)
                        .selected(subtitles.color == color)
                        .focus(self.control_handle(&id, cx)),
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_appearance(|a| a.subtitles.color = color, window, cx)
                    }),
                )
                .child(
                    div()
                        .size(px(18.))
                        .rounded_full()
                        .bg(rgb(color))
                        .border_1()
                        .border_color(rgba(0x00000040)),
                );
            subtitle_color_dots = subtitle_color_dots.child(self.focusable(
                dot,
                &id,
                Some(name.into()),
                13.,
                (0., 0.),
                cx,
            ));
        }
        let subtitle_background = self.segmented(
            "subtitle-background",
            &[
                (SubtitleBackground::Outline, tr("Outline")),
                (SubtitleBackground::Box, tr("Box")),
            ],
            subtitles.background,
            cx,
            |this, background, window, cx| {
                this.set_appearance(|a| a.subtitles.background = background, window, cx)
            },
        );
        let subtitle_outline = self.choice_select(
            "subtitle-outline",
            tr("Outline"),
            &subtitle_outlines(),
            subtitles.outline,
            cx,
            |this, outline, window, cx| {
                this.set_appearance(|a| a.subtitles.outline = outline, window, cx)
            },
        );
        let subtitle_shadow = self.switch(
            "subtitle-shadow",
            tr("Shadow"),
            subtitles.shadow,
            cx,
            |this, window, cx| {
                this.set_appearance(|a| a.subtitles.shadow = !a.subtitles.shadow, window, cx)
            },
        );
        let subtitle_override = self.switch(
            "subtitle-override",
            tr("Restyle styled subtitles"),
            subtitles.override_styled,
            cx,
            |this, window, cx| {
                this.set_appearance(
                    |a| a.subtitles.override_styled = !a.subtitles.override_styled,
                    window,
                    cx,
                )
            },
        );
        let raised = SUBTITLE_POSITION.1 - subtitles.position;
        let subtitle_position = h_flex()
            .gap_3()
            .child(
                div()
                    .min_w(t.font(64.))
                    .whitespace_nowrap()
                    .text_right()
                    .text_color(t.muted)
                    .child(if raised == 0 {
                        tr("Bottom").to_owned()
                    } else {
                        format!("{raised}% up")
                    }),
            )
            .child(self.slider(
                "subtitle-position",
                tr("Subtitle position"),
                raised as f32,
                (0., (SUBTITLE_POSITION.1 - SUBTITLE_POSITION.0) as f32),
                5.,
                160.,
                cx,
                |this, value, window, cx| {
                    let position = SUBTITLE_POSITION.1 - value.round() as u32;
                    this.set_appearance(|a| a.subtitles.position = position, window, cx)
                },
            ));
        let language = row(
            &t,
            Some("list"),
            tr("Language"),
            crate::i18n::needs_restart(appearance.language)
                .then(|| tr("Takes effect when Flick restarts").into()),
            self.language_select(cx),
        );
        let gap = || div().h(px(24.));
        let note = |text: &'static str| {
            div()
                .mb_2()
                .text_size(t.font(t.text_size - 1.))
                .text_color(t.muted)
                .child(text)
        };
        let body = match self.settings_section {
            SettingsSection::General | SettingsSection::Shortcuts => v_flex()
                .child(group(&t, vec![language.into_any_element()]))
                .child(gap())
                .child(section_title(&t, tr("Updates")))
                .child(group(&t, vec![self.update_row(cx)]))
                .child(gap())
                .child(section_title(&t, tr("Setup")))
                .child(group(&t, vec![self.setup_row(cx)])),
            SettingsSection::Appearance => v_flex()
                .child(note(tr("The interface style changes window chrome, controls, typography, and the player for each platform.")))
                .child(platform_row)
                .child(self.fold(
                    MORE_STYLES,
                    tr("More styles"),
                    Some("Cloudflare, Vercel, Linear, PostHog"),
                    v_flex()
                        .child(note(tr("The app shell, controls, type, icons, and colors of each company's product.")))
                        .child(company_row),
                    cx,
                ))
                .child(div().h(px(16.)))
                .child(group(
                    &t,
                    vec![
                        row(
                            &t,
                            Some("sun"),
                            tr("Color scheme"),
                            Some(tr("Auto follows your system setting").into()),
                            scheme,
                        )
                        .into_any_element(),
                        row(&t, Some("palette"), tr("Accent color"), None, dots).into_any_element(),
                    ],
                )),
            SettingsSection::Accessibility => v_flex().child(group(
                &t,
                vec![
                    row(&t, Some("sun"), tr("Text size"), None, text_size).into_any_element(),
                    row(
                        &t,
                        Some("eye-off"),
                        tr("Contrast"),
                        Some(tr("Auto follows your system's increased-contrast setting").into()),
                        contrast,
                    )
                    .into_any_element(),
                    row(
                        &t,
                        Some("monitor"),
                        tr("Reduce motion"),
                        Some(tr("Shows player controls without fades. Auto follows your system").into()),
                        motion,
                    )
                    .into_any_element(),
                    row(
                        &t,
                        Some("info"),
                        tr("Show button labels"),
                        Some(tr("Toolbar buttons show text as well as icons").into()),
                        labels,
                    )
                    .into_any_element(),
                ],
            )),
            SettingsSection::Playback => v_flex()
                .child(group(
                    &t,
                    [
                        row(
                            &t,
                            Some("eye-off"),
                            tr("Hide controls while playing"),
                            Some(tr("After 2.5 seconds without pointer movement").into()),
                            autohide,
                        )
                        .into_any_element(),
                        row(
                            &t,
                            Some("play"),
                            tr("Play the next video automatically"),
                            Some(tr("The next episode or queued video starts after an 8-second countdown").into()),
                            autoplay,
                        )
                        .into_any_element(),
                    ]
                    .into_iter()
                    .chain(self.playback_rows(cx))
                    .collect(),
                ))
                .child(gap())
                .child(self.screenshot_settings(cx))
                .child(self.fold(
                    MORE_PLAYBACK,
                    tr("More playback options"),
                    None,
                    group(&t, self.more_playback_rows(cx)),
                    cx,
                )),
            SettingsSection::Audio => self.audio_settings(cx),
            SettingsSection::Subtitles => v_flex()
                .child(self.subtitle_preview(cx))
                .child(group(
                    &t,
                    vec![
                        row(&t, Some("captions"), tr("Size"), None, subtitle_size).into_any_element(),
                        row(&t, Some("palette"), tr("Color"), None, subtitle_color_dots).into_any_element(),
                        row(
                            &t,
                            Some("captions"),
                            tr("Background"),
                            Some(tr("Box draws a dark background behind each line").into()),
                            subtitle_background,
                        )
                        .into_any_element(),
                        row(&t, Some("captions"), tr("Outline"), None, subtitle_outline).into_any_element(),
                        row(&t, Some("captions"), tr("Shadow"), None, subtitle_shadow).into_any_element(),
                        row(
                            &t,
                            Some("captions"),
                            tr("Position"),
                            Some(tr("Subtitles still move above visible controls").into()),
                            subtitle_position,
                        )
                        .into_any_element(),
                        row(
                            &t,
                            Some("captions"),
                            tr("Font"),
                            Some(tr("A font family for plain subtitles; press Return to apply").into()),
                            div()
                                .w(px(240.))
                                .child(self.text_field(&self.preference_fields.subtitle_font, cx)),
                        )
                        .into_any_element(),
                    ],
                ))
                .child(gap())
                .child(group(
                    &t,
                    vec![
                        row(
                            &t,
                            Some("search"),
                            tr("Subtitle languages"),
                            None,
                            self.subtitle_language_chips(cx),
                        )
                        .into_any_element(),
                        row(
                            &t,
                            Some("search"),
                            tr("OpenSubtitles API key"),
                            Some(tr("Create a free key at opensubtitles.com to search from the player").into()),
                            div().w(px(240.)).child(self.text_field(&self.subtitle_key_field, cx)),
                        )
                        .into_any_element(),
                    ],
                ))
                .child(self.fold(
                    OLDER_SUBTITLES,
                    tr("Older and styled subtitle files"),
                    None,
                    group(
                        &t,
                        vec![
                            row(
                                &t,
                                Some("captions"),
                                tr("Restyle styled subtitles"),
                                Some(tr("Use these settings for ASS subtitles with their own fonts and colors").into()),
                                subtitle_override,
                            )
                            .into_any_element(),
                            row(
                                &t,
                                Some("captions"),
                                tr("Text encoding"),
                                Some(tr("For older subtitle files, such as cp1256 or big5; empty detects it").into()),
                                div()
                                    .w(px(240.))
                                    .child(self.text_field(&self.preference_fields.subtitle_encoding, cx)),
                            )
                            .into_any_element(),
                        ],
                    ),
                    cx,
                )),
            SettingsSection::Sharing => v_flex()
                .child(self.remote_settings(cx))
                .child(div().h(px(16.)))
                .child(self.remote_download_settings(cx))
                .child(gap())
                .child(self.transfer_settings(cx))
                .child(gap())
                .child(self.web_remote_settings(cx)),
            SettingsSection::Advanced => v_flex()
                .child(self.overlay_settings(cx))
                .child(gap())
                .child(self.advanced_settings(cx)),
        };
        v_flex().w_full().max_w(px(760.)).child(body)
    }

    fn update_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        row(
            t,
            Some("download"),
            tr("Check for updates"),
            Some(
                trf(
                    "This is Flick {0}. Flick asks GitHub for the newest release when it opens and every 12 hours",
                    &[&(env!("CARGO_PKG_VERSION"))],
                )
                .into(),
            ),
            self.switch(
                "update-checks",
                tr("Check for updates"),
                self.store.data.updates.check,
                cx,
                |this, _, cx| this.set_update_checks(!this.store.data.updates.check, cx),
            ),
        )
        .into_any_element()
    }

    fn setup_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        row(
            t,
            Some("rotate-ccw"),
            tr("Set up Flick again"),
            Some(
                tr("Choose where your videos are, whether to share this library, and where downloads go")
                    .into(),
            ),
            self.button("setup-again", None, tr("Set Up Again…"), false, cx, |this, _, cx| {
                this.start_onboarding(cx)
            }),
        )
        .into_any_element()
    }

    /// The languages subtitles are searched in, each removable, and a list
    /// to add another from.
    fn subtitle_language_chips(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let codes = super::select_ui::subtitle_codes(&self.store.data.subtitle_languages);
        let mut chips = h_flex().flex_wrap().justify_end().gap_1p5().max_w(px(320.));
        for (index, code) in codes.iter().enumerate() {
            let name = super::select_ui::subtitle_language(code)
                .map_or_else(|| code.clone(), |language| language.label().to_owned());
            let removed = code.clone();
            chips = chips.child(
                h_flex()
                    .h(px(24.))
                    .pl_2p5()
                    .pr_0p5()
                    .gap_0p5()
                    .rounded_full()
                    .bg(t.control)
                    .child(div().whitespace_nowrap().child(name.clone()))
                    .child(self.icon_button(
                        ("subtitle-language-remove", index),
                        "x",
                        trf("Remove {0}", &[&name]),
                        cx,
                        move |this, _, cx| {
                            let mut codes = super::select_ui::subtitle_codes(
                                &this.store.data.subtitle_languages,
                            );
                            codes.retain(|code| *code != removed);
                            this.set_subtitle_languages(codes, cx);
                        },
                    )),
            );
        }
        chips.child(self.select_button(
            "subtitle-language-add",
            tr("Add"),
            tr("Subtitle languages"),
            || super::select_ui::MenuKind::SubtitleLanguage,
            cx,
        ))
    }

    /// A still of how subtitles will look: the sample line over a dark
    /// scene, in the chosen size, color, background, outline, shadow,
    /// position, and font.
    fn subtitle_preview(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let style = &self.store.data.appearance.subtitles;
        let size = 17. * style.scale;
        let color = rgb(style.color);
        let boxed = style.background == SubtitleBackground::Box;
        let raised = SUBTITLE_POSITION.1.saturating_sub(style.position) as f32;
        let height = 132.;
        let bottom = 10. + raised / 100. * (height - 20.);
        let font: Option<SharedString> =
            (!style.font.trim().is_empty()).then(|| style.font.trim().to_owned().into());
        let sample = tr("This is how subtitles will look.");
        let line = |fill: Rgba| {
            div()
                .whitespace_nowrap()
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fill)
                .when_some(font.clone(), |d, font| d.font_family(font))
                .child(sample)
        };
        // Outlines and shadows are copies of the line drawn behind it.
        let mut layers = div().relative();
        let outline = if boxed { 0. } else { style.outline / 2. };
        if style.shadow && !boxed {
            layers = layers.child(
                line(rgba(0x000000aa))
                    .absolute()
                    .left(px(outline + 1.5))
                    .top(px(outline + 2.)),
            );
        }
        if outline > 0. {
            for (x, y) in [
                (-1., 0.),
                (1., 0.),
                (0., -1.),
                (0., 1.),
                (-1., -1.),
                (1., 1.),
                (-1., 1.),
                (1., -1.),
            ] {
                layers = layers.child(
                    line(rgb(0x000000))
                        .absolute()
                        .left(px(x * outline))
                        .top(px(y * outline)),
                );
            }
        }
        layers = layers.child(line(color).relative());
        let layers = if boxed {
            div()
                .px_1p5()
                .rounded(px(3.))
                .bg(rgba(0x000000b3))
                .child(layers)
        } else {
            layers
        };
        div()
            .id("subtitle-preview")
            .relative()
            .mb_4()
            .h(px(height))
            .rounded(px(t.card_radius))
            .overflow_hidden()
            .bg(linear_gradient(
                160.,
                linear_color_stop(rgb(0x3a5068), 0.),
                linear_color_stop(rgb(0x5a4030), 1.),
            ))
            .a11y(A11y::new("subtitle-preview", A11yRole::Image, sample))
            .child(
                h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(bottom))
                    .justify_center()
                    .child(layers),
            )
    }

    /// Playback settings in More playback options: how seeking lands, the
    /// video engine, scaling, and keys from other apps.
    fn more_playback_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme().clone();
        let player = self.store.data.player.clone();
        let mut rows = vec![
            row(
                &t,
                Some("rotate-cw"),
                tr("Exact seeking"),
                Some(
                    tr("Off jumps to the nearest keyframe, which is faster on large files").into(),
                ),
                self.switch(
                    "exact-seek",
                    tr("Exact seeking"),
                    player.exact_seek,
                    cx,
                    |this, _, cx| this.set_player(|p| p.exact_seek = !p.exact_seek, cx),
                ),
            )
            .into_any_element(),
        ];
        if cfg!(target_os = "macos") {
            rows.push(
                row(
                    &t,
                    Some("monitor"),
                    tr("Play with macOS's video engine when possible"),
                    Some(
                        tr("H.264, HEVC, and ProRes videos without subtitles use a third of the power. Effects, subtitles, and audio effects switch to Flick's own engine in place")
                            .into(),
                    ),
                    self.switch("system-player", tr("Play with macOS's video engine when possible"), player.system_player, cx, |this, _, cx| {
                        this.set_player(|p| p.system_player = !p.system_player, cx)
                    }),
                )
                .into_any_element(),
            );
            rows.push(
                row(
                    &t,
                    Some("keyboard"),
                    tr("Control playback from any app"),
                    Some(crate::global_keys::description().into()),
                    self.switch(
                        "global-keys",
                        tr("Control playback from any app"),
                        player.global_keys,
                        cx,
                        |this, _, cx| this.set_player(|p| p.global_keys = !p.global_keys, cx),
                    ),
                )
                .into_any_element(),
            );
            // Only the GPU renderer, on macOS, scales with libmpv's shaders.
            rows.push(
                row(
                    &t,
                    Some("monitor"),
                    tr("High-quality scaling"),
                    Some(
                        tr("Sharper resizing with more GPU work. Off uses about half the power, as other players do")
                            .into(),
                    ),
                    self.switch(
                        "high-quality-video",
                        tr("High-quality scaling"),
                        player.high_quality_video,
                        cx,
                        |this, _, cx| this.set_player(|p| p.high_quality_video = !p.high_quality_video, cx),
                    ),
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// Playback rows from the player preferences: the queue, seeking by
    /// key, the controls' layout, and floating.
    fn playback_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme().clone();
        let player = self.store.data.player.clone();
        let queue = self.switch(
            "queue-folder",
            tr("Queue the rest of the folder"),
            player.queue_folder,
            cx,
            |this, _, cx| this.set_player(|p| p.queue_folder = !p.queue_folder, cx),
        );
        let steps: Vec<(u32, &'static str)> = SEEK_STEPS
            .into_iter()
            .zip(["5 s", "10 s", "15 s", "30 s"])
            .collect();
        let step = self.segmented(
            "seek-step",
            &steps,
            player.seek_step,
            cx,
            |this, step, _, cx| this.set_player(|p| p.seek_step = step, cx),
        );
        let controls = self.choice_select(
            "controls-layout",
            tr("Player controls"),
            &[
                (ControlsChoice::Style, tr("Match Style")),
                (ControlsChoice::Floating, tr("Floating")),
                (ControlsChoice::Bar, tr("Bar")),
                (ControlsChoice::Compact, tr("Compact")),
            ],
            player.controls,
            cx,
            |this, controls, _, cx| this.set_player(|p| p.controls = controls, cx),
        );
        let mut rows = vec![
            row(
                &t,
                Some("film"),
                tr("Queue the rest of the folder"),
                Some(tr("A video outside a show plays on into the next one in its folder").into()),
                queue,
            )
            .into_any_element(),
            row(&t, Some("rotate-cw"), tr("Arrow keys seek"), None, step).into_any_element(),
            row(
                &t,
                Some("sliders"),
                tr("Player controls"),
                Some(tr("Match Style uses the controls of the interface style").into()),
                controls,
            )
            .into_any_element(),
        ];
        // Linux window managers offer no portable way to float.
        if !cfg!(target_os = "linux") {
            rows.push(
                row(
                    &t,
                    Some("picture-in-picture"),
                    tr("Float on top while playing"),
                    Some(tr("The window stays above others until the video pauses or ends").into()),
                    self.switch(
                        "float-while-playing",
                        tr("Float on top while playing"),
                        player.float_while_playing,
                        cx,
                        |this, _, cx| {
                            this.set_player(|p| p.float_while_playing = !p.float_while_playing, cx)
                        },
                    ),
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// Control from a browser or a VLC remote app, as VLC's web interface.
    fn web_remote_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let settings = self.store.data.web_remote.clone();
        let enabled = self.switch(
            "web-remote",
            tr("Control from a phone"),
            settings.enabled,
            cx,
            |this, _, cx| {
                let remote = &mut this.store.data.web_remote;
                remote.enabled = !remote.enabled;
                if remote.password.is_empty() {
                    remote.password = crate::web_remote::new_password();
                }
                this.persist();
                this.apply_web_remote();
                cx.notify();
            },
        );
        let mut rows = vec![
            row(
                &t,
                Some("monitor"),
                tr("Control from a phone"),
                Some(
                    tr("Open the address in a browser on the same network, or add it to a VLC remote app")
                        .into(),
                ),
                enabled,
            )
            .into_any_element(),
        ];
        if settings.enabled {
            let port = settings.port;
            let addresses: Vec<String> = crate::web_remote::addresses()
                .into_iter()
                .map(|ip| format!("http://{ip}:{port}"))
                .collect();
            let address = addresses.first().cloned().unwrap_or_default();
            rows.push(
                row(
                    &t,
                    Some("share-2"),
                    tr("Address"),
                    Some(if addresses.is_empty() {
                        tr("No network connection").into()
                    } else {
                        addresses.join("  ·  ").into()
                    }),
                    self.button(
                        "web-remote-copy-address",
                        Some("copy"),
                        tr("Copy"),
                        false,
                        cx,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                        },
                    ),
                )
                .into_any_element(),
            );
            let password = settings.password.clone();
            rows.push(
                row(
                    &t,
                    Some("keyboard"),
                    tr("Password"),
                    Some(trf("{0} · Any user name works, as in VLC", &[&password]).into()),
                    h_flex()
                        .gap_2()
                        .child(self.button(
                            "web-remote-copy-password",
                            Some("copy"),
                            tr("Copy"),
                            false,
                            cx,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(password.clone()));
                            },
                        ))
                        .child(self.button(
                            "web-remote-new-password",
                            Some("rotate-ccw"),
                            tr("New"),
                            false,
                            cx,
                            |this, _, cx| {
                                this.store.data.web_remote.password =
                                    crate::web_remote::new_password();
                                this.persist();
                                // A running server keeps its password until
                                // it restarts.
                                this.web_remote = None;
                                this.apply_web_remote();
                                cx.notify();
                            },
                        )),
                )
                .into_any_element(),
            );
            if let Some(error) = self.web_remote_error.clone() {
                rows.push(
                    row(
                        &t,
                        Some("circle-alert"),
                        tr("Not running"),
                        Some(error.into()),
                        div(),
                    )
                    .into_any_element(),
                );
            }
        }
        v_flex()
            .child(section_title(&t, tr("Remote Control")))
            .child(group(&t, rows))
    }

    fn audio_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let player = self.store.data.player.clone();
        let volumes: Vec<(u32, &'static str)> = MAX_VOLUMES
            .into_iter()
            .zip(["100%", "150%", "200%"])
            .collect();
        let max_volume = self.segmented(
            "max-volume",
            &volumes,
            player.max_volume,
            cx,
            |this, max, _, cx| this.set_player(|p| p.max_volume = max, cx),
        );
        let replaygain = self.segmented(
            "replaygain",
            &[
                (ReplayGain::Off, tr("Off")),
                (ReplayGain::Track, tr("Track")),
                (ReplayGain::Album, tr("Album")),
            ],
            player.replaygain,
            cx,
            |this, gain, _, cx| this.set_player(|p| p.replaygain = gain, cx),
        );
        let mut rows = vec![
            row(
                &t,
                Some("volume-2"),
                tr("Maximum volume"),
                Some(tr("Above 100% amplifies quiet videos and can distort loud ones").into()),
                max_volume,
            )
            .into_any_element(),
            row(
                &t,
                Some("audio-lines"),
                "ReplayGain",
                Some(tr("Evens out loudness using the file's ReplayGain tags").into()),
                replaygain,
            )
            .into_any_element(),
        ];
        let channels: Vec<(crate::player_prefs::Channels, &'static str)> =
            crate::player_prefs::Channels::ALL
                .into_iter()
                .map(|choice| (choice, choice.label()))
                .collect();
        let channels = self.choice_select(
            "audio-channels",
            tr("Output channels"),
            &channels,
            player.channels,
            cx,
            |this, channels, _, cx| this.set_player(|p| p.channels = channels, cx),
        );
        let passthrough = self.switch(
            "passthrough",
            tr("Pass surround sound through"),
            player.passthrough,
            cx,
            |this, _, cx| this.set_player(|p| p.passthrough = !p.passthrough, cx),
        );
        rows.push(
            row(
                &t,
                Some("volume-2"),
                tr("Output channels"),
                Some(
                    tr("Stereo or Mono mixes surround sound down; Auto follows the device").into(),
                ),
                channels,
            )
            .into_any_element(),
        );
        rows.push(
            row(
                &t,
                Some("audio-lines"),
                tr("Pass surround sound through"),
                Some(
                    tr("Sends Dolby and DTS untouched to a receiver over HDMI or optical, which decodes them")
                        .into(),
                ),
                passthrough,
            )
            .into_any_element(),
        );
        if cfg!(target_os = "macos") {
            let spatial = self.switch(
                "spatial-audio",
                tr("Spatial Audio"),
                player.spatial_audio,
                cx,
                |this, _, cx| this.set_player(|p| p.spatial_audio = !p.spatial_audio, cx),
            );
            rows.push(
                row(
                    &t,
                    Some("audio-lines"),
                    tr("Spatial Audio"),
                    Some(tr("Plays through AVFoundation, for Spatial Audio with AirPods").into()),
                    spatial,
                )
                .into_any_element(),
            );
        }
        v_flex().child(group(&t, rows))
    }

    fn screenshot_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let player = self.store.data.player.clone();
        let format = self.segmented(
            "screenshot-format",
            &[
                (ScreenshotFormat::Png, "PNG"),
                (ScreenshotFormat::Jpeg, "JPEG"),
            ],
            player.screenshot_format,
            cx,
            |this, format, _, cx| this.set_player(|p| p.screenshot_format = format, cx),
        );
        let subtitles = self.switch(
            "screenshot-subtitles",
            tr("Include subtitles"),
            player.screenshot_subtitles,
            cx,
            |this, _, cx| this.set_player(|p| p.screenshot_subtitles = !p.screenshot_subtitles, cx),
        );
        let button = self.switch(
            "screenshot-button",
            tr("Show screenshot button"),
            player.screenshot_button,
            cx,
            |this, _, cx| this.set_player(|p| p.screenshot_button = !p.screenshot_button, cx),
        );
        let folder = player
            .screenshot_folder
            .clone()
            .or_else(crate::screenshot::folder)
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let custom = player.screenshot_folder.is_some();
        let chooser = h_flex()
            .gap_2()
            .child(self.button(
                "screenshot-folder",
                Some("folder-open"),
                tr("Choose…"),
                false,
                cx,
                |this, window, cx| this.choose_screenshot_folder(window, cx),
            ))
            .when(custom, |d| {
                d.child(self.button(
                    "screenshot-folder-default",
                    None,
                    tr("Use Default"),
                    false,
                    cx,
                    |this, _, cx| this.set_player(|p| p.screenshot_folder = None, cx),
                ))
            });
        v_flex()
            .child(section_title(&t, tr("Screenshots")))
            .child(group(
                &t,
                vec![
                    row(
                        &t,
                        Some("camera"),
                        tr("Show screenshot button"),
                        Some(tr("A camera button in the player controls saves the frame").into()),
                        button,
                    )
                    .into_any_element(),
                    row(&t, Some("camera"), tr("Format"), None, format).into_any_element(),
                    row(
                        &t,
                        Some("captions"),
                        tr("Include subtitles"),
                        None,
                        subtitles,
                    )
                    .into_any_element(),
                    row(
                        &t,
                        Some("folder-open"),
                        tr("Folder"),
                        Some(folder.into()),
                        chooser,
                    )
                    .into_any_element(),
                ],
            ))
    }

    fn advanced_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let field = |input| div().w(px(280.)).child(self.text_field(input, cx));
        let fields = &self.preference_fields;
        v_flex()
            .child(
                div()
                    .mb_2()
                    .text_size(t.font(t.text_size - 1.))
                    .text_color(t.muted)
                    .child(tr("Filters use mpv's syntax and apply to every video. Press Return in a field to apply it.")),
            )
            .child(group(
                &t,
                vec![
                    row(&t, Some("sliders"), tr("Video filters"), None, field(&fields.video_filters))
                        .into_any_element(),
                    row(&t, Some("audio-lines"), tr("Audio filters"), None, field(&fields.audio_filters))
                        .into_any_element(),
                    row(
                        &t,
                        Some("keyboard"),
                        tr("mpv options"),
                        Some(tr("Set after Flick's own, such as interpolation=yes; video-sync=display-resample").into()),
                        field(&fields.mpv_options),
                    )
                    .into_any_element(),
                    row(
                        &t,
                        Some("info"),
                        tr("Log file"),
                        Some(tr("Flick's and libmpv's messages, for reporting a problem").into()),
                        h_flex()
                            .gap_2()
                            .child(self.button("show-messages", Some("list"), tr("Messages"), false, cx, |this, window, cx| {
                                this.show_page(Page::Messages, window, cx)
                            }))
                            .child(self.button("show-log", Some("folder-open"), tr("Show Log"), false, cx, |this, _, cx| {
                                this.show_log(cx)
                            })),
                    )
                    .into_any_element(),
                    self.scripts_row(cx),
                    self.ipc_row(cx),
                ],
            ))
    }

    /// mpv's Lua and JavaScript scripts, as VLC's extensions.
    fn scripts_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let player = &self.store.data.player;
        let folder = player
            .scripts_folder
            .clone()
            .unwrap_or_else(crate::scripts::default_folder);
        let count = crate::scripts::find(&folder).len();
        let detail = match (player.scripts, count) {
            (_, 0) => trf("Put .lua or .js scripts in {0}", &[&folder.display()]),
            (true, 1) => tr("1 script runs in the player").to_owned(),
            (true, n) => trf("{0} scripts run in the player", &[&n]),
            (false, 1) => tr("1 script found; turn on to run it").to_owned(),
            (false, n) => trf("{0} scripts found; turn on to run them", &[&n]),
        };
        let shown = folder.clone();
        row(
            &t,
            Some("keyboard"),
            tr("mpv scripts"),
            Some(detail.into()),
            h_flex()
                .gap_2()
                .child(self.button(
                    "scripts-folder",
                    Some("folder-open"),
                    tr("Show Folder"),
                    false,
                    cx,
                    move |_, _, cx| {
                        let _ = std::fs::create_dir_all(&shown);
                        cx.reveal_path(&shown);
                    },
                ))
                .child(self.switch(
                    "scripts",
                    tr("mpv scripts"),
                    player.scripts,
                    cx,
                    |this, _, cx| this.set_player(|p| p.scripts = !p.scripts, cx),
                )),
        )
        .into_any_element()
    }

    /// mpv's JSON IPC, as VLC's RC interface.
    fn ipc_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        row(
            &t,
            Some("share-2"),
            tr("Control by other programs"),
            Some(trf("mpv's JSON IPC at {0}", &[&crate::scripts::ipc_path()]).into()),
            self.switch(
                "ipc",
                tr("Control by other programs"),
                self.store.data.player.ipc,
                cx,
                |this, _, cx| this.set_player(|p| p.ipc = !p.ipc, cx),
            ),
        )
        .into_any_element()
    }

    fn choose_screenshot_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Save screenshots here").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.set_player(|p| p.screenshot_folder = Some(path), cx)
                });
            }
        })
        .detach();
    }

    fn transfer_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let preferences = &self.store.data.transfers;
        let mut rows = vec![row(&t, Some("share-2"), tr("Keep sharing completed downloads"),
            Some(tr("When off, completed downloads pause. Explicit shares keep sharing. Transfers stop when Flick closes.").into()),
            self.switch("seed-completed", tr("Keep sharing completed downloads"), preferences.seed_completed.unwrap_or(false), cx, |this, _, cx| {
                let enabled = !this.store.data.transfers.seed_completed.unwrap_or(false);
                this.store.data.transfers.seed_completed = Some(enabled);
                this.update_transfer_preferences(cx);
            })).into_any_element()];
        for (upload, key, label, bps) in [
            (
                false,
                "download-limit",
                tr("Download limit"),
                preferences.download_bps,
            ),
            (
                true,
                "upload-limit",
                tr("Upload limit"),
                preferences.upload_bps,
            ),
        ] {
            // 0 is unlimited; each step adds 256 KiB/s, up to 32 MiB/s.
            let value = bps as f32 / (256. * 1024.);
            let control = h_flex()
                .gap_3()
                .child(div().text_color(t.muted).child(if bps == 0 {
                    tr("Unlimited").to_owned()
                } else {
                    format!("{}/s", flick_core::library::format_bytes(u64::from(bps)))
                }))
                .child(self.slider(
                    key,
                    label,
                    value,
                    (0., 128.),
                    1.,
                    160.,
                    cx,
                    move |this, value, _, cx| {
                        let bps = (value * 256. * 1024.) as u32;
                        if upload {
                            this.store.data.transfers.upload_bps = bps;
                        } else {
                            this.store.data.transfers.download_bps = bps;
                        }
                        this.update_transfer_preferences(cx);
                    },
                ));
            rows.push(
                row(
                    &t,
                    None,
                    label,
                    Some(tr("Applies immediately to torrent transfers · 0 = unlimited").into()),
                    control,
                )
                .into_any_element(),
            );
        }
        v_flex()
            .child(section_title(&t, tr("Transfers")))
            .child(group(&t, rows))
    }

    /// Libraries on other Flicks over Tailscale: add one with its pairing
    /// string, then rename it, choose its default quality, refresh, or remove.
    fn remote_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let fields = &self.remote.fields;
        let mut rows = Vec::new();
        for (index, server) in self
            .remote
            .servers(&self.store.data)
            .into_iter()
            .enumerate()
        {
            let renaming = fields
                .renaming
                .as_ref()
                .filter(|(id, _)| *id == server.id)
                .map(|(_, field)| field.clone());
            let mut trailing = h_flex().gap_2();
            trailing = match renaming {
                Some(field) => trailing
                    .child(div().w(px(180.)).child(self.text_field(&field, cx)))
                    .child(self.button(
                        ("remote-rename-done", index),
                        None,
                        tr("Done"),
                        true,
                        cx,
                        |this, _, cx| {
                            this.remote.fields.renaming = None;
                            cx.notify();
                        },
                    )),
                None => {
                    let id = server.id.clone();
                    let name = server.name.clone();
                    trailing.child(self.button(
                        ("remote-rename", index),
                        None,
                        tr("Rename"),
                        false,
                        cx,
                        move |this, window, cx| this.rename_remote(&id, &name, window, cx),
                    ))
                }
            };
            let offered = server.qualities();
            let id = server.id.clone();
            trailing = trailing.child(self.button(
                ("remote-quality", index),
                Some("monitor"),
                trf(
                    "Quality: {0}",
                    &[&crate::remote_quality::quality_label(server.quality)],
                ),
                false,
                cx,
                move |this, _, cx| {
                    let current = this
                        .store
                        .data
                        .remote
                        .servers
                        .iter()
                        .find(|server| server.id == id)
                        .map(|server| server.quality);
                    if let Some(current) = current {
                        let next = crate::remote_client::next_quality(current, &offered);
                        this.remote.set_quality(&mut this.store.data, &id, next);
                        this.persist();
                        cx.notify();
                    }
                },
            ));
            let saved = self.saved_server(&server.id);
            if let Some(wake) = saved.and_then(|saved| {
                self.wake_button(("remote-wake", index), saved, &server.status, cx)
            }) {
                trailing = trailing.child(wake);
            }
            let id = server.id.clone();
            trailing = trailing.child(self.icon_button(
                ("remote-refresh", index),
                "rotate-cw",
                tr("Refresh"),
                cx,
                move |this, _, cx| {
                    this.remote.refresh_server(&this.store.data, &id);
                    cx.notify();
                },
            ));
            let id = server.id.clone();
            trailing = trailing.child(self.icon_button(
                ("remote-remove", index),
                "x",
                trf("Remove {0}", &[&server.name]),
                cx,
                move |this, window, cx| {
                    this.remote.remove_server(&mut this.store.data, &id);
                    for image in this.remote.take_dropped_images() {
                        let _ = window.drop_image(image);
                    }
                    this.persist();
                    cx.notify();
                },
            ));
            let mut detail = format!("{} · {}", server.address, server.summary());
            if let Some(woke) = self.wake_line(&server.id, &server.status) {
                detail = format!("{detail} · {woke}");
            }
            rows.push(
                row(
                    &t,
                    Some("library"),
                    server.name.clone(),
                    Some(detail.into()),
                    trailing,
                )
                .into_any_element(),
            );
            let auto = saved.is_none_or(|saved| saved.auto_quality);
            let id = server.id.clone();
            rows.push(
                row(
                    &t,
                    None,
                    tr("Automatic quality"),
                    Some(
                        trf(
                            "Drops one tier when {0} buffers early in a video",
                            &[&server.name],
                        )
                        .into(),
                    ),
                    self.keyed_switch(
                        ("remote-auto-quality", index),
                        tr("Automatic quality"),
                        auto,
                        cx,
                        move |this, _, cx| {
                            if let Some(server) = this
                                .store
                                .data
                                .remote
                                .servers
                                .iter_mut()
                                .find(|server| server.id == id)
                            {
                                server.auto_quality = !server.auto_quality;
                                this.persist();
                            }
                            cx.notify();
                        },
                    ),
                )
                .into_any_element(),
            );
        }
        let add = match &fields.pairing {
            Some(field) => h_flex()
                .gap_2()
                .child(div().w(px(260.)).child(self.text_field(field, cx)))
                .child(self.button(
                    "remote-add",
                    Some("plus"),
                    tr("Add"),
                    true,
                    cx,
                    |this, _, cx| this.submit_pairing(cx),
                ))
                .child(self.icon_button(
                    "remote-add-cancel",
                    "x",
                    tr("Cancel"),
                    cx,
                    |this, _, cx| {
                        this.remote.fields.pairing = None;
                        this.remote.fields.pairing_error = None;
                        this.remote_ui.discovery.code = None;
                        cx.notify();
                    },
                )),
            None => h_flex().child(self.button(
                "remote-add",
                Some("plus"),
                tr("Add Server…"),
                false,
                cx,
                |this, window, cx| this.open_pairing_field(window, cx),
            )),
        };
        let adding = fields.pairing.is_some();
        rows.push(
            row(
                &t,
                Some("plus"),
                tr("Add a remote library"),
                Some(
                    if adding {
                        tr("Paste the pairing string shown by Flick on the other machine")
                    } else {
                        tr("Find a Flick on your Tailscale network, or paste its pairing string")
                    }
                    .into(),
                ),
                add,
            )
            .into_any_element(),
        );
        if adding {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .child(self.discovery_list(cx))
                    .into_any_element(),
            );
        }
        let (serve_rows, serve_error) = self.serve_rows(cx);
        rows.extend(serve_rows);
        // Keeping awake and the pairing code matter while the library is shared.
        if self.store.data.remote.serve {
            rows.extend(self.serve_extra_rows(cx));
        }
        v_flex()
            .child(section_title(&t, tr("Remote Libraries")))
            .child(
                div()
                    .mb_2()
                    .text_size(t.font(t.text_size - 1.))
                    .text_color(t.muted)
                    .child(tr(
                        "Watch videos stored on another Flick in your Tailscale network.",
                    )),
            )
            .child(group(&t, rows))
            .when_some(fields.pairing_error.clone(), |d, error| {
                d.child(div().mt_2().child(notice(&t, true, error)))
            })
            .when_some(serve_error, |d, error| {
                d.child(div().mt_2().child(notice(&t, true, error)))
            })
    }

    /// "Let paired Flicks download to this Mac": the owner's switch, where
    /// their downloads go, and the folders they may seed from.
    fn remote_download_settings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let remote = &self.store.data.remote;
        let allow = remote.allow_downloads;
        let mut detail =
            tr("Paired Flicks can start torrents, link downloads, and shares on this computer")
                .to_owned();
        if allow && !remote.serve {
            detail.push_str(". Turn on Share my library on Tailscale to accept them");
        }
        let mut rows = vec![
            row(
                &t,
                Some("download"),
                if cfg!(target_os = "macos") {
                    tr("Let paired Flicks download to this Mac")
                } else {
                    tr("Let paired Flicks download to this computer")
                },
                Some(detail.into()),
                self.switch(
                    "remote-allow-downloads",
                    tr("Let paired Flicks download to this computer"),
                    allow,
                    cx,
                    move |this, _, cx| {
                        this.store.data.remote.allow_downloads = !allow;
                        this.remote_downloads_changed(cx);
                    },
                ),
            )
            .into_any_element(),
        ];
        let folder = remote
            .download_dir
            .clone()
            .unwrap_or_else(|| self.services.download_dir.clone());
        let free = crate::remote_serve::storage(&folder).free_bytes;
        let mut folder_actions = h_flex().gap_2().child(self.button(
            "remote-download-folder",
            Some("folder-open"),
            tr("Choose…"),
            false,
            cx,
            |this, window, cx| this.choose_remote_folder(false, window, cx),
        ));
        if remote.download_dir.is_some() {
            folder_actions = folder_actions.child(self.button(
                "remote-download-folder-reset",
                None,
                tr("Use Default"),
                false,
                cx,
                |this, _, cx| {
                    this.store.data.remote.download_dir = None;
                    this.remote_downloads_changed(cx);
                },
            ));
        }
        rows.push(
            row(
                &t,
                Some("folder-open"),
                tr("Downloads folder"),
                Some(
                    trf(
                        "{0} · {1} free",
                        &[&folder.display(), &flick_core::library::format_bytes(free)],
                    )
                    .into(),
                ),
                folder_actions,
            )
            .into_any_element(),
        );
        for (index, root) in remote.share_roots.iter().enumerate() {
            let removed = root.clone();
            rows.push(
                row(
                    &t,
                    Some("share-2"),
                    root.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root.display().to_string()),
                    Some(root.display().to_string().into()),
                    self.icon_button(
                        ("remote-share-root-remove", index),
                        "x",
                        trf("Stop offering {0}", &[&root.display()]),
                        cx,
                        move |this, _, cx| {
                            this.store
                                .data
                                .remote
                                .share_roots
                                .retain(|root| *root != removed);
                            this.remote_downloads_changed(cx);
                        },
                    ),
                )
                .into_any_element(),
            );
        }
        rows.push(
            row(
                &t,
                Some("folder-plus"),
                tr("Folders others may seed from"),
                Some(
                    if remote.share_roots.is_empty() {
                        tr("None yet. Paired Flicks can share only files inside these folders")
                    } else {
                        tr("Paired Flicks can share only files inside these folders")
                    }
                    .into(),
                ),
                self.button(
                    "remote-share-root-add",
                    Some("plus"),
                    tr("Add Folder…"),
                    false,
                    cx,
                    |this, window, cx| this.choose_remote_folder(true, window, cx),
                ),
            )
            .into_any_element(),
        );
        if !allow {
            rows.truncate(1);
        }
        v_flex().child(group(&t, rows)).when(allow, |d| {
            d.child(
                div()
                    .mt_2()
                    .text_size(t.font(t.text_size - 1.))
                    .text_color(t.muted)
                    .child(tr("Completed downloads follow Keep sharing completed downloads in Transfers. Bandwidth limits apply too.")),
            )
        })
    }

    /// The in-app server's rows after its switch and pairing string: the
    /// pairing code while it runs, and "Keep this Mac awake while sharing"
    /// on macOS. Onboarding's sharing step shows them too.
    pub(super) fn serve_extra_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = cx.theme().clone();
        let mut rows = Vec::new();
        if matches!(
            self.serve.status(),
            crate::remote_serve::ServeStatus::Running { .. }
        ) {
            rows.push(self.pairing_code_row(cx).into_any_element());
        }
        if cfg!(target_os = "macos") {
            let on = self.store.data.remote.keep_awake;
            let detail = if on && self.serve.keeping_awake().is_some() {
                tr("On now. The Mac does not idle-sleep while sharing; the display still can")
            } else {
                tr("The Mac does not idle-sleep while sharing; the display still can")
            };
            rows.push(
                row(
                    &t,
                    Some("sun"),
                    tr("Keep this Mac awake while sharing"),
                    Some(detail.into()),
                    self.switch(
                        "remote-serve-keep-awake",
                        tr("Keep this Mac awake while sharing"),
                        on,
                        cx,
                        move |this, _, cx| {
                            this.store.data.remote.keep_awake = !on;
                            this.serve.set_keep_awake(!on);
                            this.persist();
                            cx.notify();
                        },
                    ),
                )
                .into_any_element(),
            );
        }
        rows
    }

    /// "Show Pairing Code", or the open code in large digits with how long
    /// it lasts, Copy, and New Code.
    fn pairing_code_row(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let name = self.serve.server_name().unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                tr("this Mac").to_owned()
            } else {
                tr("this computer").to_owned()
            }
        });
        let Some((code, left)) = self.serve.pairing_code() else {
            return row(
                &t,
                None,
                tr("Pairing code"),
                Some(
                    trf("Other Flicks find {0} by name and type a code shown here. A code lasts ten minutes", &[&name])
                    .into(),
                ),
                self.button(
                    "remote-serve-pair-code",
                    None,
                    tr("Show Pairing Code"),
                    false,
                    cx,
                    |this, _, cx| this.show_pairing_code(cx),
                ),
            );
        };
        let minutes = left.as_secs().div_ceil(60);
        let spaced = match code.split_at_checked(3) {
            Some((first, second)) => format!("{first} {second}"),
            None => code.clone(),
        };
        let copied = self.serve.code_copied();
        let trailing = h_flex()
            .gap_3()
            .child(
                div()
                    .text_size(t.font(t.text_size + 12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(spaced),
            )
            .child(self.button(
                "remote-serve-pair-code-copy",
                Some("copy"),
                if copied { tr("Copied") } else { tr("Copy") },
                true,
                cx,
                move |this, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                    this.serve.mark_code_copied();
                    cx.notify();
                },
            ))
            .child(self.button(
                "remote-serve-pair-code-new",
                Some("rotate-ccw"),
                tr("New Code"),
                false,
                cx,
                |this, _, cx| this.show_pairing_code(cx),
            ));
        row(
            &t,
            None,
            tr("Pairing code"),
            Some(
                trf(
                    "On the other Flick, choose {0} and type this code. Expires in {1} min",
                    &[&name, &minutes],
                )
                .into(),
            ),
            trailing,
        )
    }

    /// Opens a code, replacing any open one, and redraws while it counts
    /// down, until it is used, expires, is replaced, or the server stops.
    pub(super) fn show_pairing_code(&mut self, cx: &mut Context<Self>) {
        let opened = match self.serve.open_pairing_code() {
            Ok(code) => code,
            Err(error) => {
                tracing::warn!(%error, "Could not open a pairing code");
                cx.notify();
                return;
            }
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let going = this.update(cx, |this, cx| {
                    let code = this.serve.pairing_code();
                    let now = (
                        code.as_ref().map(|(_, left)| left.as_secs().div_ceil(60)),
                        this.serve.code_copied(),
                    );
                    let ours = code.is_some_and(|(code, _)| code == opened);
                    if last != Some(now) {
                        last = Some(now);
                        cx.notify();
                    }
                    // A newer code has its own loop.
                    ours
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Saves the owner's download settings and applies them to the
    /// running server from its next request.
    fn remote_downloads_changed(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.serve
            .set_transfer_settings(crate::remote_serve::TransferSettings::from_remote(
                &self.store.data.remote,
            ));
        cx.notify();
    }

    /// Picks the downloads folder for paired Flicks, or adds a share root.
    fn choose_remote_folder(&mut self, share_root: bool, window: &Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if share_root {
                    tr("Let paired Flicks seed from this folder")
                } else {
                    tr("Download to folder")
                }
                .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _, cx| {
                    let remote = &mut this.store.data.remote;
                    if share_root {
                        if !remote.share_roots.contains(&path) {
                            remote.share_roots.push(path);
                        }
                    } else {
                        remote.download_dir = Some(path);
                    }
                    this.remote_downloads_changed(cx);
                });
            }
        })
        .detach();
    }

    /// Shows the pairing string field and focuses it.
    fn open_pairing_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| TextInput::with_placeholder(cx, "flick-remote://…"));
        cx.subscribe(&field, |this, _, event, cx| {
            match event {
                InputEvent::Changed => this.remote.fields.pairing_error = None,
                InputEvent::Submit => this.submit_pairing(cx),
            }
            cx.notify();
        })
        .detach();
        field.focus_handle(cx).focus(window);
        self.remote.fields.pairing = Some(field);
        self.remote.fields.pairing_error = None;
        self.start_discovery(cx);
        cx.notify();
    }

    /// Adds the pasted server, or explains why the string was refused.
    fn submit_pairing(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.remote.fields.pairing.clone() else {
            return;
        };
        let text = field.read(cx).value().to_owned();
        match self.remote.add_pairing(&mut self.store.data, &text) {
            Ok(_) => {
                // Closing the field drops the pasted token from the UI.
                self.remote.fields.pairing = None;
                self.remote.fields.pairing_error = None;
                self.remote_ui.discovery.code = None;
                self.persist();
            }
            Err(error) => self.remote.fields.pairing_error = Some(error),
        }
        cx.notify();
    }

    /// A switch keyed by any id, one per server.
    fn keyed_switch(
        &self,
        id: impl Into<ElementId>,
        label: &str,
        on: bool,
        cx: &Context<Self>,
        on_toggle: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.switch(id, label, on, cx, on_toggle)
    }

    /// Edits a server's name in place; every change is saved.
    fn rename_remote(&mut self, id: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut field = TextInput::with_placeholder(cx, tr("Server name"));
            field.set_value(name.to_owned(), cx);
            field
        });
        let server = id.to_owned();
        cx.subscribe(&field, move |this, input, event, cx| {
            match event {
                InputEvent::Changed => {
                    let name = input.read(cx).value().to_owned();
                    this.remote.rename(&mut this.store.data, &server, &name);
                    this.persist();
                }
                InputEvent::Submit => this.remote.fields.renaming = None,
            }
            cx.notify();
        })
        .detach();
        field.focus_handle(cx).focus(window);
        self.remote.fields.renaming = Some((id.to_owned(), field));
        cx.notify();
    }

    /// Player shortcuts with rebinding, plus the fixed keys.
    pub(super) fn shortcuts_page(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let bindings = &self.store.data.shortcuts;
        let key_pill = |text: String, active: bool| {
            div()
                .flex_none()
                .min_w(px(44.))
                .px_2()
                .py_0p5()
                .rounded(px(t.radius))
                .border_1()
                .border_color(if active { t.accent } else { t.border })
                .bg(t.control)
                .text_center()
                .text_size(t.font(12.))
                .text_color(if active { t.accent } else { t.text })
                .child(text)
        };
        let mut groups: [Vec<AnyElement>; SHORTCUT_GROUPS] = Default::default();
        for (index, shortcut) in Shortcut::ALL.into_iter().enumerate() {
            let capturing = self.capturing == Some(shortcut);
            let binding = bindings.binding(shortcut);
            let changed = binding != shortcut.default_binding();
            let mut trailing = h_flex()
                .gap_2()
                .child(key_pill(
                    if capturing {
                        tr("Press a key…").into()
                    } else {
                        display(binding)
                    },
                    capturing,
                ))
                .child(self.button(
                    ("change-shortcut", index),
                    None,
                    if capturing {
                        tr("Cancel")
                    } else {
                        tr("Change")
                    },
                    false,
                    cx,
                    move |this, _, cx| {
                        this.capturing = if this.capturing == Some(shortcut) {
                            None
                        } else {
                            Some(shortcut)
                        };
                        cx.notify();
                    },
                ));
            trailing = trailing.child(if changed {
                self.icon_button(
                    ("reset-shortcut", index),
                    "rotate-ccw",
                    trf("Restore {0}", &[&display(shortcut.default_binding())]),
                    cx,
                    move |this, _, cx| {
                        this.store.data.shortcuts.reset(shortcut);
                        this.persist();
                        cx.notify();
                    },
                )
                .into_any_element()
            } else {
                div().w(px(28.)).into_any_element()
            });
            groups[shortcut_group(shortcut)]
                .push(row(&t, None, shortcut.label(), None, trailing).into_any_element());
        }
        let command = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        let fixed = [
            ("0 – 9".to_owned(), tr("Jump to 0–90% of the video")),
            (
                format!("{command}O"),
                tr("Add videos, or open a video in the player"),
            ),
            (format!("{command}L"), tr("Load subtitles")),
            (format!("{command}K"), tr("Search")),
            (format!("{command},"), tr("Settings")),
            ("Tab / Shift+Tab".to_owned(), tr("Move between controls")),
            (tr("Arrow keys").to_owned(), tr("Move between video cards")),
            (
                "Enter / Space".to_owned(),
                tr("Activate the focused control"),
            ),
            ("Escape".to_owned(), tr("Exit fullscreen or close a menu")),
        ]
        .into_iter()
        .map(|(key, action)| row(&t, None, action, None, key_pill(key, false)).into_any_element())
        .collect();
        v_flex()
            .w_full()
            .max_w(px(760.))
            .child(
                h_flex()
                    .mb_2()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .text_size(t.font(t.text_size - 1.))
                            .text_color(t.muted)
                            .child(tr("Choose Change, then press the new key. Escape cancels.")),
                    )
                    .when(!bindings.is_default(), |d| {
                        d.child(self.button(
                            "reset-shortcuts",
                            Some("rotate-ccw"),
                            tr("Restore Defaults"),
                            false,
                            cx,
                            |this, _, cx| {
                                this.store.data.shortcuts.reset_all();
                                this.capturing = None;
                                this.persist();
                                cx.notify();
                            },
                        ))
                    }),
            )
            .child(group(
                &t,
                vec![
                    row(
                        &t,
                        Some("keyboard"),
                        tr("Keys like"),
                        Some(
                            tr("Replaces every player key with that player's; change any afterwards")
                                .into(),
                        ),
                        self.segmented(
                            "key-preset",
                            &[
                                (Preset::Flick, "Flick"),
                                (Preset::Mpv, tr("mpv and IINA")),
                                (Preset::Vlc, "VLC"),
                            ],
                            Preset::of(bindings),
                            cx,
                            |this, preset, _, cx| {
                                this.store.data.shortcuts = preset.bindings();
                                this.capturing = None;
                                this.persist();
                                cx.notify();
                            },
                        ),
                    )
                    .into_any_element(),
                ],
            ))
            .children(
                shortcut_group_titles()
                    .into_iter()
                    .zip(groups)
                    .flat_map(|(title, rows)| {
                        [
                            div().h(px(24.)).into_any_element(),
                            section_title(&t, title).into_any_element(),
                            group(&t, rows).into_any_element(),
                        ]
                    }),
            )
            .child(div().h(px(24.)))
            .child(section_title(&t, tr("Always Available")))
            .child(group(&t, fixed))
    }

    fn style_tile(
        &self,
        choice: StyleChoice,
        label: &'static str,
        detail: String,
        selected: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let preview = match choice {
            StyleChoice::System => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(linear_gradient(
                    150.,
                    linear_color_stop(rgb(0x4a4a50), 0.),
                    linear_color_stop(rgb(0x1f1f23), 1.),
                ))
                .child(icon("monitor", 30., rgba(0xffffffd9))),
            StyleChoice::Mac => mini_window(
                linear_gradient(
                    135.,
                    linear_color_stop(rgb(0xf08a6c), 0.),
                    linear_color_stop(rgb(0x7b5ce5), 1.),
                ),
                6.,
                h_flex()
                    .gap(px(3.))
                    .px(px(5.))
                    .h(px(11.))
                    .child(dot(0xff5f57))
                    .child(dot(0xfebc2e))
                    .child(dot(0x28c840)),
            ),
            StyleChoice::Windows => mini_window(
                linear_gradient(
                    160.,
                    linear_color_stop(rgb(0x3a8dff), 0.),
                    linear_color_stop(rgb(0x0b2a6b), 1.),
                ),
                3.,
                h_flex()
                    .justify_end()
                    .gap(px(5.))
                    .px(px(5.))
                    .h(px(11.))
                    .children((0..3).map(|_| div().w(px(5.)).h(px(1.)).bg(rgb(0xdddddd)))),
            ),
            StyleChoice::Gnome => mini_window(
                linear_gradient(
                    135.,
                    linear_color_stop(rgb(0x1a5fb4), 0.),
                    linear_color_stop(rgb(0x613583), 1.),
                ),
                7.,
                h_flex()
                    .justify_end()
                    .px(px(4.))
                    .h(px(13.))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(0x5a5a60))),
            ),
            StyleChoice::Cloudflare
            | StyleChoice::Vercel
            | StyleChoice::Linear
            | StyleChoice::PostHog => {
                // Each company's own colors on a wallpaper of its brand colors.
                let (angle, from, to) = match choice {
                    StyleChoice::Cloudflare => (135., 0xfbad41, 0xf6821f),
                    StyleChoice::Vercel => (160., 0x4d4d4d, 0x000000),
                    StyleChoice::Linear => (160., 0x7170ff, 0x08090a),
                    // PostHog
                    _ => (135., 0xf54e00, 0xf8be2a),
                };
                let palette =
                    crate::theme::Theme::new(choice.resolve(), t.dark, None, cx.global::<Fonts>());
                company_window(
                    linear_gradient(
                        angle,
                        linear_color_stop(rgb(from), 0.),
                        linear_color_stop(rgb(to), 1.),
                    ),
                    &palette,
                )
            }
        };
        let id = ElementId::from(("style", choice as usize));
        let tile = v_flex()
            .id(id.clone())
            .relative()
            .w(px(152.))
            .gap_1()
            .cursor_pointer()
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Tab, label)
                    .selected(selected)
                    .help(&detail)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_appearance(|a| a.style = choice, window, cx)
                }),
            )
            .child(
                div()
                    .p(px(3.))
                    .rounded(px(13.))
                    .border_2()
                    .border_color(if selected { t.accent } else { rgba(0x00000000) })
                    .child(
                        div()
                            .h(px(84.))
                            .w_full()
                            .rounded(px(9.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(t.border)
                            .child(preview),
                    ),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .px_1()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(16.))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected { t.accent } else { t.muted })
                            .when(selected, |d| {
                                d.bg(t.accent)
                                    .child(div().size(px(6.)).rounded_full().bg(t.on_accent))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .whitespace_normal()
                            .font_weight(FontWeight::MEDIUM)
                            .child(t.case(label)),
                    ),
            )
            .child(
                div()
                    .px_1()
                    .text_size(t.font(11.5))
                    .text_color(t.muted)
                    .child(detail),
            );
        self.focusable(tile, &id, None, 13., (0., 0.), cx)
    }
}

const SHORTCUT_GROUPS: usize = 5;

/// The headings player shortcuts are listed under, in order.
fn shortcut_group_titles() -> [&'static str; SHORTCUT_GROUPS] {
    [
        tr("Playback"),
        tr("Audio & subtitles"),
        tr("Picture"),
        tr("Chapters"),
        tr("Player"),
    ]
}

/// Which of [`shortcut_group_titles`] a shortcut is listed under.
fn shortcut_group(shortcut: Shortcut) -> usize {
    use Shortcut::*;
    match shortcut {
        PlayPause | SeekBack | SeekForward | FrameBack | FrameForward | ShuttleBack
        | ShuttlePause | ShuttleForward | LoopAb | LoopFile | SpeedDown | SpeedUp | SpeedReset
        | JumpBackShort | JumpForwardShort | JumpBackLong | JumpForwardLong | JumpBackHuge
        | JumpForwardHuge => 0,
        VolumeUp | VolumeDown | Mute | AudioDelayDown | AudioDelayUp | SubtitleDelayDown
        | SubtitleDelayUp | SubSyncMarkAudio | SubSyncMarkSubtitle | SubSyncApply
        | SubSyncReset | PitchDown | PitchUp => 1,
        ZoomIn | ZoomOut | ZoomReset | CycleZoom | PanLeft | PanRight | PanUp | PanDown
        | CycleAspect | CycleCrop | CycleDeinterlace | Rotate => 2,
        PreviousChapter | NextChapter | PreviousEpisode | NextEpisode | AddBookmark => 3,
        Fullscreen | PictureInPicture | Screenshot | CopyScreenshot | CopyText | MediaInfo
        | ShowShortcuts | Record => 4,
    }
}

fn dot(color: u32) -> Div {
    div().size(px(5.)).rounded_full().bg(rgb(color))
}

/// A tiny window drawn in a company style's own shell and colors.
fn company_window(wallpaper: gpui::Background, p: &crate::theme::Theme) -> Div {
    let line = |width: f32, color: Rgba| div().w(px(width)).h(px(3.)).rounded_full().bg(color);
    let links = |gap: f32| {
        v_flex()
            .gap(px(gap))
            .child(div().h(px(6.)).rounded(px(2.)).bg(p.selection))
            .child(line(18., p.muted))
            .child(line(14., p.muted))
            .child(line(16., p.muted))
    };
    let page = |top_bar: bool| {
        v_flex()
            .flex_1()
            .h_full()
            .bg(p.window)
            .when(top_bar, |d| {
                d.child(
                    h_flex()
                        .h(px(9.))
                        .px(px(5.))
                        .gap(px(3.))
                        .bg(if p.style == Style::Vercel {
                            p.chrome
                        } else {
                            p.window
                        })
                        .border_b_1()
                        .border_color(p.border)
                        .child(line(8., p.muted))
                        .child(line(10., p.text)),
                )
            })
            .child(
                v_flex()
                    .gap(px(4.))
                    .p(px(6.))
                    .child(line(28., p.text))
                    .child(
                        div()
                            .h(px(14.))
                            .rounded(px(p.card_radius.min(4.)))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border),
                    )
                    .child(
                        h_flex()
                            .gap(px(3.))
                            .child(div().w(px(20.)).h(px(7.)).rounded(px(2.)).bg(p.accent))
                            .child(
                                div()
                                    .w(px(14.))
                                    .h(px(7.))
                                    .rounded(px(2.))
                                    .bg(p.control)
                                    .border_1()
                                    .border_color(p.border),
                            ),
                    ),
            )
    };
    let sidebar = |width: f32| {
        v_flex()
            .w(px(width))
            .h_full()
            .flex_none()
            .p(px(4.))
            .bg(p.sidebar)
            .border_r_1()
            .border_color(p.border)
    };
    let body = match p.style {
        // Linear's page is an inset, rounded panel beside a sidebar that
        // sits on the window background.
        Style::Linear => h_flex()
            .size_full()
            .bg(p.chrome)
            .child(v_flex().w(px(30.)).h_full().p(px(4.)).child(links(3.)))
            .child(
                div().flex_1().h_full().py(px(3.)).pr(px(3.)).child(
                    div()
                        .size_full()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(p.border)
                        .overflow_hidden()
                        .child(page(false)),
                ),
            ),
        // Kumo's sidebar has a header strip above its links.
        Style::Cloudflare => h_flex()
            .size_full()
            .child(
                sidebar(32.)
                    .p_0()
                    .child(div().h(px(9.)).border_b_1().border_color(p.border))
                    .child(div().p(px(4.)).child(links(3.))),
            )
            .child(page(true)),
        Style::Vercel => h_flex()
            .size_full()
            .child(sidebar(32.).child(links(3.)))
            .child(page(true)),
        _ => h_flex()
            .size_full()
            .child(
                sidebar(30.)
                    .child(div().mb(px(3.)).h(px(6.)).rounded(px(2.)).bg(p.inset))
                    .child(links(2.)),
            )
            .child(page(true)),
    };
    div().relative().size_full().bg(wallpaper).child(
        div()
            .absolute()
            .left(px(18.))
            .right(px(18.))
            .top(px(16.))
            .bottom(px(-8.))
            .rounded(px(p.card_radius.min(8.)))
            .overflow_hidden()
            .border_1()
            .border_color(p.border)
            .shadow_md()
            .child(body),
    )
}

/// A tiny window on a wallpaper, used to preview each style.
fn mini_window(wallpaper: gpui::Background, radius: f32, titlebar: Div) -> Div {
    div().relative().size_full().bg(wallpaper).child(
        v_flex()
            .absolute()
            .left(px(18.))
            .right(px(18.))
            .top(px(16.))
            .bottom(px(-8.))
            .rounded(px(radius))
            .overflow_hidden()
            .bg(rgb(0x2b2b2f))
            .shadow_md()
            .child(titlebar)
            .child(
                h_flex()
                    .flex_1()
                    .items_start()
                    .child(div().w(px(32.)).h_full().bg(hsla(0., 0., 1., 0.07)))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(4.))
                            .p(px(6.))
                            .child(div().h(px(14.)).rounded(px(2.)).bg(hsla(0., 0., 1., 0.12)))
                            .child(div().h(px(14.)).rounded(px(2.)).bg(hsla(0., 0., 1., 0.08))),
                    ),
            ),
    )
}
