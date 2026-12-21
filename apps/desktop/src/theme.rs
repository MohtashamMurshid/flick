//! Interface styles. Three follow the macOS, Windows 11, and GNOME
//! conventions. Four follow a company's design system: Cloudflare's Kumo,
//! Vercel's Geist, Linear's app, and PostHog's Lemon UI.
//!
//! A style changes the window shell, controls, colors, typography, icons,
//! and metrics. Pages and playback behavior stay the same in every style.

use crate::assets::IconSet;
use crate::i18n::tr;
use gpui::{App, Global, Hsla, Pixels, Rgba, SharedString, WindowAppearance, px, rgb, rgba};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StyleChoice {
    #[default]
    System,
    Mac,
    Windows,
    Gnome,
    Cloudflare,
    Vercel,
    Linear,
    #[serde(rename = "posthog")]
    PostHog,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SchemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContrastChoice {
    /// Follow the operating system's increased-contrast setting.
    #[default]
    System,
    Standard,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MotionChoice {
    /// Follow the operating system's reduced-motion setting.
    #[default]
    System,
    /// Show controls and messages without fades or slides.
    Reduced,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleBackground {
    /// mpv's default outline and shadow.
    #[default]
    Outline,
    /// A translucent dark box behind each line.
    Box,
}

/// Subtitle appearance, applied through mpv properties.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SubtitleStyle {
    /// Multiple of mpv's default size (`sub-scale`).
    pub scale: f32,
    /// `0xRRGGBB`.
    pub color: u32,
    pub background: SubtitleBackground,
    /// mpv `sub-pos`: 100 is the bottom of the video, lower is higher.
    pub position: u32,
    /// A font family for plain subtitles; empty is mpv's default.
    pub font: String,
    /// Outline thickness in mpv's scaled pixels; 3 is mpv's default.
    pub outline: f32,
    /// A drop shadow under outlined text.
    pub shadow: bool,
    /// Draw styled (ASS) subtitles in these settings too, not their own.
    pub override_styled: bool,
    /// Text encoding for subtitle files that are not UTF-8, such as
    /// `cp1256`; empty detects it.
    pub encoding: String,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            scale: 1.,
            color: 0xffffff,
            background: SubtitleBackground::Outline,
            position: 100,
            font: String::new(),
            outline: 3.,
            shadow: false,
            override_styled: false,
            encoding: String::new(),
        }
    }
}

/// Outline thicknesses offered, in mpv's scaled pixels.
pub fn subtitle_outlines() -> [(f32, &'static str); 4] {
    [
        (0., tr("None")),
        (1.5, tr("Thin")),
        (3., tr("Normal")),
        (5., tr("Thick")),
    ]
}

/// Subtitle colors offered in Settings → Subtitles.
pub fn subtitle_colors() -> [(&'static str, u32); 4] {
    [
        (tr("White"), 0xffffff),
        (tr("Yellow"), 0xffe14d),
        (tr("Cyan"), 0x5ce1ff),
        (tr("Green"), 0x7dff7a),
    ]
}

pub const SUBTITLE_SCALE: (f32, f32) = (0.5, 2.);
pub const SUBTITLE_POSITION: (u32, u32) = (50, 100);
pub const TEXT_SCALE: (f32, f32) = (0.85, 1.5);

impl SubtitleStyle {
    fn sanitize(&mut self) {
        self.scale = (finite_clamp(self.scale, SUBTITLE_SCALE, 1.) * 100.).round() / 100.;
        self.color &= 0xffffff;
        self.position = self
            .position
            .clamp(SUBTITLE_POSITION.0, SUBTITLE_POSITION.1);
        self.outline = finite_clamp(self.outline, (0., 10.), 3.);
        self.font = self.font.trim().to_owned();
        self.encoding = self.encoding.trim().to_owned();
    }

    /// mpv properties for this style. `sub-border-style` exists from mpv
    /// 0.38; callers ignore it where unsupported, and older libmpv versions
    /// draw `sub-back-color` as the shadow color behind the outline.
    pub fn properties(&self) -> Vec<(&'static str, String)> {
        let boxed = self.background == SubtitleBackground::Box;
        vec![
            ("sub-scale", format!("{:.2}", self.scale)),
            ("sub-color", format!("#{:06X}", self.color)),
            (
                "sub-border-style",
                if boxed {
                    "background-box"
                } else {
                    "outline-and-shadow"
                }
                .into(),
            ),
            (
                "sub-back-color",
                // With an outline, libass draws the shadow in this color.
                if boxed {
                    "#B3000000"
                } else if self.shadow {
                    "#99000000"
                } else {
                    "#00000000"
                }
                .into(),
            ),
            (
                "sub-shadow-offset",
                if boxed {
                    "4"
                } else if self.shadow {
                    "2"
                } else {
                    "0"
                }
                .into(),
            ),
            (
                "sub-font",
                if self.font.is_empty() {
                    "sans-serif"
                } else {
                    &self.font
                }
                .into(),
            ),
            // mpv 0.38 renamed sub-border-size; set whichever exists.
            ("sub-outline-size", format!("{}", self.outline)),
            ("sub-border-size", format!("{}", self.outline)),
            (
                "sub-ass-override",
                if self.override_styled {
                    "force"
                } else {
                    "scale"
                }
                .into(),
            ),
            (
                "sub-codepage",
                if self.encoding.is_empty() {
                    "auto"
                } else {
                    &self.encoding
                }
                .into(),
            ),
        ]
    }
}

fn finite_clamp(value: f32, (min, max): (f32, f32), fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// The design an interface follows.
///
/// The macOS style follows macOS 27's Liquid Glass. Apple's macOS page
/// lists the changes from macOS 26: uniform toolbars, edge-to-edge
/// sidebars, colored sidebar icons, one window corner radius for every app,
/// and glass with a darkened edge. Apple publishes no sizes, so sizes and
/// colors were measured on 2026-11-29 from a reference AppKit window drawn
/// by macOS 27.2. It had a source-list sidebar, a unified toolbar,
/// standard controls, a grouped SwiftUI form, and an `NSMenu`. Desktop
/// tinting warmed its grays, and those grays are neutral here.
///
/// In dark mode the macOS style is darker than AppKit, like Raycast's
/// default "Raycast Dark" theme. Its values come from the stylesheets
/// bundled in Raycast 2.18.1, read on 2026-12-21. Raycast covers the window
/// material with 40% of its black theme background (`--color-window-bg`).
/// Its sidebar glass gets 30% black instead, with a hairline on its edge.
/// Every other fill is white at a fixed opacity over that dark window.
///
/// In both modes the macOS style takes Raycast's other choices from the
/// same stylesheets:
/// - Type: Inter, in weights 400 to 600, at its 18, 13, and 11 px sizes.
/// - Corners: 8 px on controls and 12 px on cards and panels.
/// - Controls: 32 px buttons and rows that are tinted 5% of the text color
///   on hover and 10% when current.
/// - Focus: a neutral ring, 30% of the text color.
/// - Panels: an outline 20% of the text color under a soft, layered shadow.
/// - Shortcuts: one outlined box per key.
/// - Grid tiles: a ring on hover instead of a dimmed overlay.
/// - The toolbar: a hairline under it.
///
/// The company styles come from each company's published sources, read on
/// 2026-11-29:
/// - Cloudflare: Kumo, Cloudflare's component library (github.com/cloudflare/kumo):
///   `theme-kumo.css` and the button, sidebar, tabs, switch, slider,
///   dialog, dropdown, tooltip, and layer card components.
/// - Vercel: Geist, from the `--ds-*` tokens and component markup on
///   vercel.com/geist.
/// - Linear: the `--color-*`, type, and radius tokens in linear.app's
///   stylesheets.
/// - PostHog: `frontend/src/styles/base.scss`, the navigation bar, button
///   primitives, Lemon UI components, and session replay controller in
///   github.com/PostHog/posthog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Mac,
    Windows,
    Gnome,
    Cloudflare,
    Vercel,
    Linear,
    PostHog,
}

impl Style {
    pub fn native() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Gnome
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Mac => "macOS",
            Self::Windows => "Windows",
            Self::Gnome => "GNOME",
            Self::Cloudflare => "Cloudflare",
            Self::Vercel => "Vercel",
            Self::Linear => "Linear",
            Self::PostHog => "PostHog",
        }
    }

    /// Whether this style follows a company's design system rather than a
    /// platform's.
    pub fn is_company(self) -> bool {
        matches!(
            self,
            Self::Cloudflare | Self::Vercel | Self::Linear | Self::PostHog
        )
    }

    /// Kumo's `heading-case` rule and Vercel's design.md both ask for
    /// sentence case: "Recently added", not "Recently Added".
    pub fn sentence_case(self) -> bool {
        matches!(self, Self::Cloudflare | Self::Vercel)
    }

    pub fn icons(self) -> IconSet {
        match self {
            Self::Mac | Self::Windows | Self::Gnome => IconSet::Default,
            Self::Cloudflare => IconSet::Phosphor,
            Self::Vercel | Self::Linear => IconSet::Lucide,
            Self::PostHog => IconSet::PostHog,
        }
    }
}

impl StyleChoice {
    pub fn resolve(self) -> Style {
        match self {
            Self::System => Style::native(),
            Self::Mac => Style::Mac,
            Self::Windows => Style::Windows,
            Self::Gnome => Style::Gnome,
            Self::Cloudflare => Style::Cloudflare,
            Self::Vercel => Style::Vercel,
            Self::Linear => Style::Linear,
            Self::PostHog => Style::PostHog,
        }
    }
}

/// Persisted appearance preferences.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    pub language: crate::i18n::Language,
    pub style: StyleChoice,
    pub scheme: SchemeChoice,
    /// `0xRRGGBB`, or `None` for the style's own accent.
    pub accent: Option<u32>,
    pub autohide_controls: bool,
    /// Start the next episode of a show when one ends.
    pub autoplay_next: bool,
    /// Multiple of each style's text sizes.
    pub text_scale: f32,
    pub contrast: ContrastChoice,
    pub motion: MotionChoice,
    /// Show text beside toolbar icons instead of only in tooltips.
    pub show_labels: bool,
    pub subtitles: SubtitleStyle,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            language: crate::i18n::Language::System,
            style: StyleChoice::System,
            scheme: SchemeChoice::System,
            accent: None,
            autohide_controls: true,
            autoplay_next: true,
            text_scale: 1.,
            contrast: ContrastChoice::System,
            motion: MotionChoice::System,
            show_labels: false,
            subtitles: SubtitleStyle::default(),
        }
    }
}

impl Appearance {
    pub fn sanitize(&mut self) {
        // Sliders step in hundredths; drop accumulated float noise.
        self.text_scale = (finite_clamp(self.text_scale, TEXT_SCALE, 1.) * 100.).round() / 100.;
        self.accent = self.accent.map(|accent| accent & 0xffffff);
        self.subtitles.sanitize();
    }
}

/// Accessibility settings read from the operating system. GPUI 0.2.2 does
/// not expose them, so Flick reads each platform's setting itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemPreferences {
    pub high_contrast: bool,
    pub reduce_motion: bool,
    /// macOS's Accessibility → Display → Reduce transparency. It is read on
    /// the main thread, at launch and whenever the window becomes active,
    /// by [`system_reduce_transparency`].
    pub reduce_transparency: bool,
}

impl Global for SystemPreferences {}

impl SystemPreferences {
    /// Reads the platform setting with a bounded wait. Unknown means off.
    pub fn detect() -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(Self {
                high_contrast: system_high_contrast(),
                reduce_motion: system_reduce_motion(),
                // AppKit's setting is read on the main thread instead.
                reduce_transparency: false,
            });
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_default()
    }
}

/// Whether macOS asks apps to replace translucent surfaces with solid ones
/// (Accessibility → Display → Reduce transparency, which Increase contrast
/// also turns on). Call it on the main thread. False on other systems.
pub fn system_reduce_transparency() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // SAFETY: `+[NSWorkspace sharedWorkspace]` and its
        // `accessibilityDisplayShouldReduceTransparency` property are public
        // AppKit API, messaged on the main thread.
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if workspace.is_null() {
                return false;
            }
            msg_send![workspace, accessibilityDisplayShouldReduceTransparency]
        }
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// AppKit's sidebar material, `NSVisualEffectView.Material.sidebar`, as
/// macOS 27.2 builds it in an active window. Read from the material's own
/// layers in a reference AppKit window, in light and dark mode: a backdrop
/// layer that blurs what is behind the window at a 30 pt radius and
/// saturates it (2.4× dark, 2.2× light), a translucent `fill`, then a
/// `tone` layer in a lighten (dark mode) or darken (light mode) blend that
/// keeps the result from passing the tone, then 5% of the desktop's tint.
/// An inactive window draws the fill opaque instead.
///
/// In dark mode Flick then covers the material with black, as Raycast
/// covers its sidebar glass (see [`Style`]).
///
/// The window gets the blur from AppKit (`window_ext::set_backdrop`), and
/// Flick paints [`SidebarMaterial::tint`] over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarMaterial {
    pub fill: Rgba,
    pub tone: Rgba,
    /// The tone is a lighten blend (dark mode), else a darken blend.
    pub lighten: bool,
    /// The opacity of black over the material.
    pub dim: f32,
}

impl SidebarMaterial {
    /// Dark mode: 80% `#282828`, never darker than `#242424`, under
    /// Raycast's 30% black.
    pub const DARK: Self = Self {
        fill: Rgba {
            r: 0.1569,
            g: 0.1569,
            b: 0.1569,
            a: 0.8,
        },
        tone: Rgba {
            r: 0.14,
            g: 0.14,
            b: 0.14,
            a: 1.,
        },
        lighten: true,
        dim: 0.3,
    };
    /// Light mode: 84% `#f6f6f6`, never lighter than `#e9e9e9`.
    pub const LIGHT: Self = Self {
        fill: Rgba {
            r: 0.9647,
            g: 0.9647,
            b: 0.9647,
            a: 0.84,
        },
        tone: Rgba {
            r: 0.915,
            g: 0.915,
            b: 0.915,
            a: 1.,
        },
        lighten: false,
        dim: 0.,
    };

    pub fn of(dark: bool) -> Self {
        if dark { Self::DARK } else { Self::LIGHT }
    }

    /// The material over a flat backdrop, which blurring leaves unchanged
    /// and saturating leaves gray.
    pub fn over(&self, backdrop: Rgba) -> Rgba {
        let filled = composite(self.fill, backdrop);
        let blend = |c: f32, tone: f32| {
            let c = if self.lighten {
                c.max(tone)
            } else {
                c.min(tone)
            };
            c * (1. - self.dim)
        };
        Rgba {
            r: blend(filled.r, self.tone.r),
            g: blend(filled.g, self.tone.g),
            b: blend(filled.b, self.tone.b),
            a: 1.,
        }
    }

    /// The fill and tone as one translucent color, which is all GPUI can
    /// paint: the color and opacity that give exactly the material's result
    /// over a black desktop and over a white one. Between them it stays
    /// within 1.4% of the dark material and 3.6% of the light one, whose
    /// darker tone takes over above mid-gray, and it never passes either
    /// end.
    pub fn tint(&self) -> Rgba {
        let black = self.over(Rgba {
            r: 0.,
            g: 0.,
            b: 0.,
            a: 1.,
        });
        let white = self.over(Rgba {
            r: 1.,
            g: 1.,
            b: 1.,
            a: 1.,
        });
        // Over black the tint gives a·c, over white a·c + (1 − a).
        let alpha = 1. - (white.r - black.r);
        Rgba {
            r: black.r / alpha,
            g: black.g / alpha,
            b: black.b / alpha,
            a: alpha,
        }
    }

    /// What Flick's sidebar can look like: the tint over the blurred
    /// desktop, for flat desktops from black to white in 32 steps.
    pub fn range(&self) -> Vec<Rgba> {
        let tint = self.tint();
        (0..=32)
            .map(|step| {
                let v = step as f32 / 32.;
                composite(
                    tint,
                    Rgba {
                        r: v,
                        g: v,
                        b: v,
                        a: 1.,
                    },
                )
            })
            .collect()
    }
}

/// What the window shows behind Flick's drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Everything Flick draws is opaque.
    Opaque,
    /// The window blurs the desktop behind it through the macOS sidebar
    /// material, and the sidebar lets it show. Everything else stays
    /// opaque.
    SidebarGlass,
}

impl Backdrop {
    /// Set on the window on macOS only; the tests check it everywhere.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn window_background(self) -> gpui::WindowBackgroundAppearance {
        match self {
            Self::Opaque => gpui::WindowBackgroundAppearance::Opaque,
            Self::SidebarGlass => gpui::WindowBackgroundAppearance::Blurred,
        }
    }
}

/// Sidebar labels, section headings, and icons.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarInk {
    pub text: Rgba,
    pub muted: Rgba,
    pub icon: Rgba,
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn system_reduce_motion() -> bool {
    if cfg!(target_os = "macos") {
        command_output(
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
        )
        .is_some_and(|value| value == "1")
    } else if cfg!(target_os = "windows") {
        // Off when Windows' "Animation effects" setting disables window
        // animations, which it records as MinAnimate 0.
        command_output(
            "reg",
            &[
                "query",
                r"HKCU\Control Panel\Desktop\WindowMetrics",
                "/v",
                "MinAnimate",
            ],
        )
        .and_then(|text| text.split_whitespace().last().map(str::to_owned))
        .is_some_and(|value| value == "0")
    } else {
        command_output(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "enable-animations"],
        )
        .is_some_and(|value| value == "false")
    }
}

fn system_high_contrast() -> bool {
    if cfg!(target_os = "macos") {
        command_output(
            "defaults",
            &["read", "com.apple.universalaccess", "increaseContrast"],
        )
        .is_some_and(|value| value == "1")
    } else if cfg!(target_os = "windows") {
        // HCF_HIGHCONTRASTON is bit 0 of the HighContrast flags.
        command_output(
            "reg",
            &[
                "query",
                r"HKCU\Control Panel\Accessibility\HighContrast",
                "/v",
                "Flags",
            ],
        )
        .and_then(|text| {
            let value = text.split_whitespace().last()?.to_owned();
            value
                .trim()
                .parse::<u32>()
                .ok()
                .or_else(|| u32::from_str_radix(value.trim_start_matches("0x"), 16).ok())
        })
        .is_some_and(|flags| flags & 1 == 1)
    } else {
        command_output(
            "gsettings",
            &["get", "org.gnome.desktop.a11y.interface", "high-contrast"],
        )
        .is_some_and(|value| value == "true")
    }
}

/// Accent colors offered in Settings → Appearance, in display order.
pub fn accents() -> [(&'static str, u32); 8] {
    [
        (tr("Blue"), 0x2f7cf6),
        (tr("Purple"), 0x9a5cf0),
        (tr("Pink"), 0xe2508f),
        (tr("Red"), 0xe5484d),
        (tr("Orange"), 0xf0802b),
        (tr("Yellow"), 0xd9a400),
        (tr("Green"), 0x3fa34d),
        (tr("Graphite"), 0x8a8a8f),
    ]
}

/// Interface fonts available on this machine for each style.
pub struct Fonts {
    windows: SharedString,
    gnome: SharedString,
    /// PostHog's RoundHog when installed, else the next font in PostHog's
    /// stack that this platform has: -apple-system, then Inter.
    posthog: SharedString,
    /// A monospaced family for times and key hints.
    mono: SharedString,
}

impl Global for Fonts {}

#[cfg(test)]
impl Fonts {
    /// Fonts for tests that build themes without a window.
    pub fn for_tests() -> Self {
        Self {
            windows: "Inter".into(),
            gnome: "Inter".into(),
            posthog: "Inter".into(),
            mono: "Geist Mono".into(),
        }
    }
}

impl Fonts {
    /// The Windows and GNOME styles use the platform UI font, and the macOS
    /// style uses Inter, as Raycast does. Other styles use the closest
    /// installed family and fall back to the bundled Inter.
    pub fn detect(cx: &App) -> Self {
        let names = cx
            .text_system()
            .all_font_names()
            .into_iter()
            .collect::<HashSet<_>>();
        let pick = |native: bool, families: &[&str]| -> SharedString {
            if native {
                return ".SystemUIFont".into();
            }
            families
                .iter()
                .find(|family| names.contains(**family))
                .map_or_else(|| "Inter".into(), |family| (*family).to_owned().into())
        };
        let mono = [
            "SF Mono",
            "Menlo",
            "Cascadia Mono",
            "Consolas",
            "DejaVu Sans Mono",
        ]
        .iter()
        .find(|family| names.contains(**family))
        .map_or_else(|| "Geist Mono".into(), |family| (*family).to_owned().into());
        Self {
            windows: pick(
                cfg!(target_os = "windows"),
                &["Segoe UI Variable Text", "Segoe UI"],
            ),
            gnome: pick(false, &["Adwaita Sans", "Cantarell"]),
            posthog: if names.contains("RoundHog") {
                "RoundHog".into()
            } else {
                pick(cfg!(target_os = "macos"), &[])
            },
            mono,
        }
    }

    /// The interface font and monospaced font for a style.
    fn for_style(&self, style: Style) -> (SharedString, SharedString) {
        let mono = self.mono.clone();
        match style {
            // Raycast sets InterVariable on macOS too; Flick bundles Inter.
            Style::Mac => ("Inter".into(), mono),
            Style::Windows => (self.windows.clone(), mono),
            Style::Gnome => (self.gnome.clone(), mono),
            // Kumo's documentation and Linear set Inter, which Flick bundles.
            Style::Cloudflare | Style::Linear => ("Inter".into(), mono),
            // Geist and Geist Mono are bundled.
            Style::Vercel => ("Geist".into(), "Geist Mono".into()),
            Style::PostHog => (self.posthog.clone(), mono),
        }
    }
}

/// Sizes that differ between design systems, used by the shared controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
    /// Text button height and horizontal padding.
    pub button: (f32, f32),
    /// Square icon button size.
    pub icon_button: f32,
    /// Text field and search field height.
    pub field: f32,
    /// Switch width, height, and knob size.
    pub switch: (f32, f32, f32),
    /// Checkbox size and corner radius.
    pub checkbox: (f32, f32),
    /// Sidebar item height, corner radius, gap before the label, and icon
    /// size.
    pub nav: (f32, f32, f32, f32),
    /// Grouped-list row padding, horizontal and vertical, and minimum height.
    pub row: (f32, f32, f32),
    /// Corner radius of menus and popovers.
    pub menu_radius: f32,
    /// Size of the page title above page content, or 0 where the toolbar or
    /// header bar shows it.
    pub page_title: f32,
}

impl Spec {
    pub fn of(style: Style) -> Self {
        match style {
            // Raycast on macOS 27:
            // - 32 px medium buttons with 8 px corners
            // - Raycast's large switch, which matches macOS 27's 54x24 with a
            //   32x20 capsule knob (in `switch_look`)
            // - 14 px checkboxes
            // - 28 px sidebar rows with 8 px corners and a 10 px gap before
            //   the label
            // - form rows 16 px in from the edge
            // - 12 px panel corners
            // The toolbar search field stays a 38 pt glass capsule beside
            // macOS 27's toolbar capsules.
            Style::Mac => Self {
                button: (32., 12.),
                icon_button: 28.,
                field: 38.,
                switch: (54., 24., 20.),
                checkbox: (14., 4.),
                nav: (28., 8., 10., 16.),
                row: (16., 10., 44.),
                menu_radius: 12.,
                page_title: 0.,
            },
            Style::Windows => Self {
                button: (32., 14.),
                icon_button: 34.,
                field: 32.,
                switch: (40., 20., 12.),
                checkbox: (20., 4.),
                nav: (36., 4., 14., 18.),
                row: (16., 12., 64.),
                menu_radius: 8.,
                page_title: 28.,
            },
            Style::Gnome => Self {
                button: (34., 14.),
                icon_button: 34.,
                field: 34.,
                switch: (46., 26., 22.),
                checkbox: (18., 5.),
                nav: (36., 6., 12., 18.),
                row: (14., 10., 56.),
                menu_radius: 12.,
                page_title: 0.,
            },
            // Kumo: h-9 buttons and inputs, size-8.5 icon buttons, a
            // 42x26 switch, min-h-8.5 sidebar items, and the 30 px
            // semibold `heading` that its PageHeader and ResourceList
            // blocks use for page titles.
            Style::Cloudflare => Self {
                button: (36., 12.),
                icon_button: 34.,
                field: 36.,
                switch: (42., 26., 20.),
                checkbox: (16., 4.),
                nav: (34., 8., 10., 18.),
                row: (16., 14., 56.),
                menu_radius: 8.,
                page_title: 30.,
            },
            // Geist: 32 px small buttons and inputs, a 36x20 toggle,
            // heading-32 page titles.
            Style::Vercel => Self {
                button: (32., 12.),
                icon_button: 32.,
                field: 32.,
                switch: (36., 20., 16.),
                checkbox: (16., 4.),
                nav: (32., 6., 8., 16.),
                row: (24., 16., 64.),
                menu_radius: 12.,
                page_title: 32.,
            },
            // Linear: 28 px controls, 13 px type, a small pill toggle.
            Style::Linear => Self {
                button: (28., 12.),
                icon_button: 28.,
                field: 28.,
                switch: (28., 16., 12.),
                checkbox: (14., 4.),
                nav: (28., 6., 8., 16.),
                row: (16., 12., 52.),
                menu_radius: 8.,
                page_title: 20.,
            },
            // Lemon UI: 30 px button faces on a 3 px frame, LemonSwitch's
            // 13 px handle, the 215 px navigation bar.
            Style::PostHog => Self {
                button: (30., 10.),
                icon_button: 30.,
                field: 34.,
                switch: (28., 15., 13.),
                checkbox: (16., 4.),
                nav: (30., 6., 8., 16.),
                row: (16., 12., 52.),
                menu_radius: 6.,
                page_title: 20.,
            },
        }
    }
}

#[derive(Clone)]
pub struct Theme {
    pub style: Style,
    pub dark: bool,
    pub font: SharedString,
    /// Times, sizes, and key hints.
    pub mono: SharedString,
    /// Body text size before [`Theme::font`] applies the text scale.
    pub text_size: f32,
    /// The user's text size, as a multiple of each style's sizes.
    pub text_scale: f32,
    pub high_contrast: bool,
    /// Show changes without fades or slides.
    pub reduce_motion: bool,
    /// macOS asks for solid surfaces instead of translucent ones.
    pub reduce_transparency: bool,
    pub spec: Spec,
    /// Page content background.
    pub window: Rgba,
    /// Title bar and Windows Mica backdrop.
    pub chrome: Rgba,
    /// The opaque sidebar. The macOS style shows the desktop through its
    /// sidebar instead, where [`Theme::backdrop`] allows.
    pub sidebar: Rgba,
    /// Sidebar text and icons that stay readable over the macOS sidebar
    /// material on any desktop. Other styles use their usual colors.
    pub glass_ink: SidebarInk,
    /// Cards and grouped lists.
    pub surface: Rgba,
    /// Menus, popovers, and tooltips.
    pub popover: Rgba,
    pub control: Rgba,
    pub control_hover: Rgba,
    pub selection: Rgba,
    /// A recessed fill behind segmented controls and slider tracks.
    pub inset: Rgba,
    pub border: Rgba,
    /// A fainter divider than [`Theme::border`].
    pub hairline: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    /// Fills behind [`Theme::on_accent`] labels, selection marks, and bars.
    pub accent: Rgba,
    pub on_accent: Rgba,
    /// The accent used for text, such as links.
    pub accent_text: Rgba,
    /// The keyboard focus ring.
    pub focus_ring: Rgba,
    pub danger: Rgba,
    pub radius: f32,
    pub card_radius: f32,
    pub window_radius: f32,
    pub titlebar_height: f32,
    pub sidebar_width: f32,
}

impl Global for Theme {}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

/// Resolves preferences against the system appearance and installs the theme.
pub fn apply(cx: &mut App, appearance: &Appearance) {
    if !cx.has_global::<Fonts>() {
        let fonts = Fonts::detect(cx);
        cx.set_global(fonts);
    }
    let dark = match appearance.scheme {
        SchemeChoice::Light => false,
        SchemeChoice::Dark => true,
        SchemeChoice::System => matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    };
    let mut theme = Theme::new(
        appearance.style.resolve(),
        dark,
        appearance.accent,
        cx.global::<Fonts>(),
    );
    theme.text_scale = appearance.text_scale;
    // Labels in the sidebar keep fitting at larger text sizes.
    theme.sidebar_width *= appearance.text_scale.max(1.);
    let high = match appearance.contrast {
        ContrastChoice::High => true,
        ContrastChoice::Standard => false,
        ContrastChoice::System => cx
            .try_global::<SystemPreferences>()
            .is_some_and(|prefs| prefs.high_contrast),
    };
    if high {
        theme.raise_contrast();
    }
    theme.reduce_motion = match appearance.motion {
        MotionChoice::Reduced => true,
        MotionChoice::Full => false,
        MotionChoice::System => cx
            .try_global::<SystemPreferences>()
            .is_some_and(|prefs| prefs.reduce_motion),
    };
    theme.reduce_transparency = cx
        .try_global::<SystemPreferences>()
        .is_some_and(|prefs| prefs.reduce_transparency);
    crate::assets::set_icon_set(theme.style.icons());
    cx.set_global(theme);
}

impl Theme {
    pub fn new(style: Style, dark: bool, accent: Option<u32>, fonts: &Fonts) -> Self {
        let mut theme = if style.is_company() {
            Self::company(style, dark)
        } else {
            Self::platform(style, dark)
        };
        (theme.font, theme.mono) = fonts.for_style(style);
        if let Some(accent) = accent {
            theme.accent = rgb(accent);
            theme.on_accent = rgb(if luminance(accent) > 0.55 {
                0x000000
            } else {
                0xffffff
            });
        }
        // Company styles keep their own link color unless an accent is chosen.
        if accent.is_some() || !style.is_company() {
            theme.accent_text = theme.accent;
        }
        theme.meet_contrast(TEXT_CONTRAST);
        theme.glass_ink = theme.ink_over_glass();
        theme
    }

    /// What shows behind the window in `view`: the macOS style on macOS lets
    /// the blurred desktop through its sidebar, unless high contrast or
    /// Reduce transparency asks for solid surfaces. The player, onboarding,
    /// and every other style stay opaque.
    pub fn backdrop(&self, library: bool) -> Backdrop {
        self.backdrop_on(cfg!(target_os = "macos"), library)
    }

    fn backdrop_on(&self, macos: bool, library: bool) -> Backdrop {
        if macos
            && library
            && self.style == Style::Mac
            && !self.high_contrast
            && !self.reduce_transparency
        {
            Backdrop::SidebarGlass
        } else {
            Backdrop::Opaque
        }
    }

    /// The sidebar's fill and colors. Over the glass it is the sidebar
    /// material's tint while the window is active, and solid while it is
    /// inactive, as Finder's sidebar is. Its text and icons keep their
    /// glass colors either way, so they don't change on focus.
    pub fn sidebar_look(&self, backdrop: Backdrop, active: bool) -> (Rgba, SidebarInk) {
        match backdrop {
            Backdrop::SidebarGlass if active => {
                (SidebarMaterial::of(self.dark).tint(), self.glass_ink)
            }
            Backdrop::SidebarGlass => (self.sidebar, self.glass_ink),
            Backdrop::Opaque => (
                self.sidebar,
                SidebarInk {
                    text: self.text,
                    muted: self.muted,
                    icon: self.accent,
                },
            ),
        }
    }

    /// Text, headings, and icons moved just far enough in lightness to meet
    /// WCAG AA over the sidebar material on every desktop from black to
    /// white, on plain rows and on the current or hovered row.
    fn ink_over_glass(&self) -> SidebarInk {
        let plain = SidebarMaterial::of(self.dark).range();
        let rows: Vec<Rgba> = plain
            .iter()
            .flat_map(|bg| [*bg, composite(self.selection, *bg)])
            .collect();
        SidebarInk {
            text: ensure_contrast(self.text, &rows, TEXT_CONTRAST),
            // Section headings sit on plain rows; the Downloads count sits
            // on a row, which can be the current one.
            muted: ensure_contrast(self.muted, &rows, TEXT_CONTRAST),
            icon: ensure_contrast(self.accent, &rows, GRAPHIC_CONTRAST),
        }
    }

    fn platform(style: Style, dark: bool) -> Self {
        let mut theme = match (style, dark) {
            // Dark mode follows Raycast Dark (see `Style`). The toolbar and
            // the page are one surface, as Raycast's search bar and list
            // are. The accent stays the system blue, because Raycast's own
            // accent also follows the system's.
            (Style::Mac, true) => Self {
                // 40% black over Raycast's `#262626` window base.
                window: rgb(0x171717),
                chrome: rgb(0x171717),
                // An inactive window's sidebar: white 5% over the window.
                sidebar: rgb(0x232323),
                surface: rgba(0xffffff0d),       // fg-5, Raycast's cards
                popover: rgb(0x1e1e1e),          // Raycast's dark overlay panel
                control: rgba(0xffffff1a),       // fg-10, --color-surface-control
                control_hover: rgba(0xffffff26), // a step toward fg-20
                selection: rgba(0xffffff1a),     // fg-10, list selection
                border: rgba(0xffffff1a),        // fg-10, --color-border-separator
                text: rgb(0xffffff),             // Raycast Dark's foreground
                muted: rgb(0xa2a2a2),            // fg-60 over the window
                accent: rgb(0x0a84ff),
                on_accent: rgb(0xffffff),
                ..Self::base(style, dark)
            },
            // macOS 27, measured (see `Style`). Both the toolbar and the
            // page are white.
            (Style::Mac, false) => Self {
                window: rgb(0xffffff),
                chrome: rgb(0xffffff),
                sidebar: rgb(0xf3f3f3),
                surface: rgba(0x00000008),
                popover: rgb(0xfdfdfd),
                control: rgba(0x00000013),
                control_hover: rgba(0x0000001f),
                selection: rgba(0x00000010),
                border: rgba(0x0000001a),
                text: rgb(0x1d1d1f),
                muted: rgb(0x6e6e73),
                accent: rgb(0x007aff),
                on_accent: rgb(0xffffff),
                ..Self::base(style, dark)
            },
            (Style::Windows, true) => Self {
                window: rgb(0x272727),
                chrome: rgb(0x202020),
                sidebar: rgb(0x202020),
                surface: rgba(0xffffff0d),
                popover: rgb(0x2c2c2c),
                control: rgba(0xffffff0f),
                control_hover: rgba(0xffffff17),
                selection: rgba(0xffffff0f),
                border: rgba(0xffffff12),
                text: rgb(0xffffff),
                muted: rgb(0xc5c5c5),
                accent: rgb(0x4cc2ff),
                on_accent: rgb(0x000000),
                ..Self::base(style, dark)
            },
            (Style::Windows, false) => Self {
                window: rgb(0xf9f9f9),
                chrome: rgb(0xeef0f3),
                sidebar: rgb(0xeef0f3),
                surface: rgb(0xffffff),
                popover: rgb(0xf9f9f9),
                control: rgba(0xffffffb3),
                control_hover: rgba(0x0000000a),
                selection: rgba(0x0000000a),
                border: rgba(0x00000014),
                text: rgb(0x1b1b1b),
                muted: rgb(0x5d5d5d),
                accent: rgb(0x005fb8),
                on_accent: rgb(0xffffff),
                ..Self::base(style, dark)
            },
            (Style::Gnome, true) => Self {
                window: rgb(0x222226),
                chrome: rgb(0x222226),
                sidebar: rgb(0x2e2e32),
                surface: rgba(0xffffff14),
                popover: rgb(0x36363a),
                control: rgba(0xffffff1a),
                control_hover: rgba(0xffffff26),
                selection: rgba(0xffffff1a),
                border: rgba(0xffffff14),
                text: rgb(0xffffff),
                muted: rgba(0xffffff8c),
                accent: rgb(0x3584e4),
                on_accent: rgb(0xffffff),
                ..Self::base(style, dark)
            },
            (Style::Gnome, false) => Self {
                window: rgb(0xfafafb),
                chrome: rgb(0xfafafb),
                sidebar: rgb(0xebebed),
                surface: rgb(0xffffff),
                popover: rgb(0xffffff),
                control: rgba(0x00000614),
                control_hover: rgba(0x00000621),
                selection: rgba(0x0000061a),
                border: rgba(0x00000614),
                text: rgba(0x000006cc),
                muted: rgba(0x00000680),
                accent: rgb(0x3584e4),
                on_accent: rgb(0xffffff),
                ..Self::base(style, dark)
            },
            _ => return Self::company(style, dark),
        };
        theme.inset = match (style, dark) {
            // Raycast's switches are fg-20 when off, and its slider tracks
            // and checkboxes follow them.
            (Style::Mac, true) => rgba(0xffffff33),
            // macOS 27's slider tracks, switches when off, and checkboxes
            // are a step darker than its buttons.
            (Style::Mac, false) => rgba(0x0000001a),
            _ => theme.control,
        };
        theme.hairline = theme.border;
        theme
    }

    /// Each company's own tokens, named in the comments. `accent_text` is
    /// the company's link color.
    fn company(style: Style, dark: bool) -> Self {
        let base = Self::base(style, dark);
        match (style, dark) {
            // Kumo. Interactive fills are `kumo-brand` blue, as in
            // Cloudflare's dashboard; the orange is kept for the logo.
            (Style::Cloudflare, false) => Self {
                window: rgb(0xfbfbfb),        // kumo-canvas
                chrome: rgb(0xfbfbfb),        // kumo-canvas
                sidebar: rgb(0xffffff),       // kumo-base
                surface: rgb(0xffffff),       // kumo-base
                popover: rgb(0xffffff),       // kumo-control
                control: rgb(0xffffff),       // kumo-control
                control_hover: rgb(0xf5f5f5), // kumo-tint
                selection: rgb(0xf5f5f5),     // kumo-tint
                inset: rgb(0xf2f2f2),         // kumo-recessed
                border: rgba(0x0a0a0a1a),     // kumo-line
                hairline: rgb(0xe9e9e9),      // kumo-hairline
                text: rgb(0x18181b),          // kumo-default
                muted: rgb(0x737373),         // kumo-subtle
                accent: rgb(0x056dff),        // kumo-brand
                on_accent: rgb(0xffffff),
                accent_text: rgb(0x193cb8), // kumo-link
                danger: rgb(0xc10007),      // kumo-danger text
                ..base
            },
            (Style::Cloudflare, _) => Self {
                window: rgb(0x030303),        // kumo-canvas
                chrome: rgb(0x030303),        // kumo-canvas
                sidebar: rgb(0x0f0f0f),       // kumo-base
                surface: rgb(0x0f0f0f),       // kumo-base
                popover: rgb(0x171717),       // kumo-control
                control: rgb(0x171717),       // kumo-control
                control_hover: rgb(0x262626), // kumo-tint
                selection: rgb(0x262626),     // kumo-tint
                inset: rgb(0x0b0b0b),         // kumo-recessed
                border: rgb(0x333333),        // kumo-line
                hairline: rgb(0x262626),      // kumo-hairline
                text: rgb(0xf5f5f5),          // neutral-100
                muted: rgb(0xa1a1a1),         // kumo-subtle
                accent: rgb(0x0462e6),        // kumo-brand
                on_accent: rgb(0xffffff),
                accent_text: rgb(0x51a2ff), // kumo-link
                danger: rgb(0xff6467),      // kumo-danger text
                ..base
            },
            // Geist is monochrome: primary buttons are gray-1000 on
            // background-100. Pages sit on background-200; cards, the
            // sidebar, and the header on background-100.
            (Style::Vercel, false) => Self {
                window: rgb(0xfafafa),           // background-200
                chrome: rgb(0xffffff),           // background-100
                sidebar: rgb(0xffffff),          // background-100
                surface: rgb(0xffffff),          // background-100
                popover: rgb(0xffffff),          // material-menu
                control: rgb(0xffffff),          // background-100
                control_hover: rgba(0x0000000d), // gray-alpha-100
                selection: rgba(0x00000014),     // gray-alpha-200
                inset: rgb(0xf2f2f2),            // gray-100
                border: rgba(0x00000014),        // gray-alpha-400
                hairline: rgba(0x0000000d),      // gray-alpha-100
                text: rgb(0x171717),             // gray-1000
                muted: rgb(0x4d4d4d),            // gray-900
                accent: rgb(0x171717),           // gray-1000
                on_accent: rgb(0xffffff),
                accent_text: rgb(0x0068d6), // blue-900
                danger: rgb(0xcb2a2f),      // red-900
                ..base
            },
            (Style::Vercel, _) => Self {
                window: rgb(0x000000),           // background-200
                chrome: rgb(0x0a0a0a),           // background-100
                sidebar: rgb(0x0a0a0a),          // background-100
                surface: rgb(0x0a0a0a),          // background-100
                popover: rgb(0x0a0a0a),          // material-menu
                control: rgb(0x0a0a0a),          // background-100
                control_hover: rgba(0xffffff0f), // gray-alpha-100
                selection: rgba(0xffffff17),     // gray-alpha-200
                inset: rgb(0x1a1a1a),            // gray-100
                border: rgba(0xffffff24),        // gray-alpha-400
                hairline: rgba(0xffffff17),      // gray-alpha-200
                text: rgb(0xededed),             // gray-1000
                muted: rgb(0xa1a1a1),            // gray-900
                accent: rgb(0xededed),           // gray-1000
                on_accent: rgb(0x0a0a0a),
                accent_text: rgb(0x52a8ff), // blue-900
                danger: rgb(0xff6166),      // red-900
                ..base
            },
            // Linear: the sidebar sits on the window background and the page
            // is an inset panel with a border.
            (Style::Linear, false) => Self {
                window: rgb(0xffffff),  // bg-primary
                chrome: rgb(0xf4f2f4),  // bg-tertiary
                sidebar: rgb(0xf4f2f4), // bg-tertiary
                surface: rgb(0xf9f8f9), // bg-secondary
                popover: rgb(0xffffff), // bg-primary
                control: rgb(0xffffff), // bg-primary
                control_hover: rgba(0x0000000a),
                selection: rgba(0x0000000f),
                inset: rgb(0xeeedef),       // bg-quaternary
                border: rgb(0xe4e2e4),      // border-secondary
                hairline: rgb(0xe9e8ea),    // border-primary
                text: rgb(0x282a30),        // text-primary
                muted: rgb(0x6f6e77),       // text-tertiary
                accent: rgb(0x5e6ad2),      // brand-bg
                on_accent: rgb(0xffffff),   // brand-text
                accent_text: rgb(0x5e6ad2), // brand-bg
                ..base
            },
            (Style::Linear, _) => Self {
                window: rgb(0x0f1011),     // bg-panel
                chrome: rgb(0x08090a),     // bg-primary
                sidebar: rgb(0x08090a),    // bg-primary
                surface: rgb(0x141516),    // bg-level-2
                popover: rgb(0x1c1c1f),    // bg-secondary
                control: rgba(0xffffff0d), // bg-translucent
                control_hover: rgba(0xffffff0d),
                selection: rgba(0xffffff12),
                inset: rgb(0x191a1b),       // bg-level-3
                border: rgb(0x23252a),      // border-primary
                hairline: rgb(0x18191a),    // line-tertiary
                text: rgb(0xf7f8f8),        // text-primary
                muted: rgb(0x8a8f98),       // text-tertiary
                accent: rgb(0x5e6ad2),      // brand-bg
                on_accent: rgb(0xffffff),   // brand-text
                accent_text: rgb(0x828fff), // link-primary
                danger: rgb(0xeb5757),
                ..base
            },
            // PostHog swaps its orange accent for yellow in dark mode.
            (Style::PostHog, false) => Self {
                window: rgb(0xf3f4f0),           // bg-primary
                chrome: rgb(0xf3f4f0),           // bg-primary
                sidebar: rgb(0xe5e7df),          // bg-surface-tertiary
                surface: rgb(0xffffff),          // bg-surface-primary
                popover: rgb(0xffffff),          // bg-surface-popover
                control: rgb(0xffffff),          // bg-fill-input
                control_hover: rgba(0x00000013), // bg-fill-highlight-75
                selection: rgba(0x0000000d),     // bg-fill-button-tertiary-active
                inset: rgba(0x0000000d),         // bg-fill-highlight-50
                border: rgb(0xdbded4),           // border-primary
                hairline: rgb(0xdbded4),         // border-primary
                text: rgb(0x0d0d0d),             // text-primary
                muted: rgb(0x666666),            // text-tertiary
                accent: rgb(0xf54e00),           // accent
                on_accent: rgb(0xffffff),
                accent_text: rgb(0xf54e00), // link-3000-light
                ..base
            },
            (_, _) => Self {
                window: rgb(0x17171c),           // bg-surface-secondary
                chrome: rgb(0x17171c),           // bg-surface-secondary
                sidebar: rgb(0x131316),          // bg-surface-tertiary
                surface: rgb(0x232429),          // bg-surface-primary
                popover: rgb(0x232429),          // bg-surface-popover
                control: rgb(0x17171c),          // bg-fill-input
                control_hover: rgba(0xffffff13), // bg-fill-highlight-inverse-75
                selection: rgba(0xffffff0d),     // bg-fill-button-tertiary-active
                inset: rgba(0xffffff0d),         // bg-fill-highlight-inverse-50
                border: rgb(0x2f3037),           // border-primary
                hairline: rgb(0x2f3037),         // border-primary
                text: rgb(0xe6e6e6),             // text-primary
                muted: rgb(0x999999),            // text-tertiary
                accent: rgb(0xf8be2a),           // accent
                on_accent: rgb(0x000000),
                accent_text: rgb(0xf1a82c), // link-3000-dark
                ..base
            },
        }
    }

    /// PostHog's Lemon UI buttons stand on a darker frame, like a key.
    /// Other themes draw flat buttons.
    pub fn button_frame(&self, primary: bool) -> Option<ButtonFrame> {
        if self.style != Style::PostHog {
            return None;
        }
        // From --primary-3000-* and --secondary-3000-* in base.scss. The
        // light primary button is white on an amber frame.
        Some(match (primary, self.dark) {
            // `surface` is white and one of the backgrounds text meets
            // contrast on, so `text` reads on this face.
            (true, false) => ButtonFrame {
                face: rgb(0xffffff),
                label: self.text,
                border: rgb(0xb17816),
                border_hover: rgb(0x8e5b03),
                frame: rgb(0xeb9d2a),
            },
            (true, true) => ButtonFrame {
                face: self.accent,
                label: self.on_accent,
                border: rgb(0xb17816),
                border_hover: rgb(0x8e5b03),
                frame: rgb(0x926826),
            },
            (false, false) => ButtonFrame {
                face: self.surface,
                label: self.text,
                border: rgb(0xcccccc),
                border_hover: rgb(0xaaaaaa),
                frame: rgb(0xe1dddd),
            },
            (false, true) => ButtonFrame {
                face: self.surface,
                label: self.text,
                border: rgb(0x4a4c52),
                border_hover: rgb(0x5e6064),
                frame: rgb(0x323232),
            },
        })
    }

    /// Adjusts lightness, keeping each hue, until text reaches `text` contrast
    /// on every page background, accent labels reach it on accent fills, and
    /// non-text accents and borders of controls reach WCAG's 3:1.
    fn meet_contrast(&mut self, text: f32) {
        let backgrounds = self.backgrounds();
        self.text = ensure_contrast(self.text, &backgrounds, text);
        self.muted = ensure_contrast(self.muted, &backgrounds, text);
        self.accent_text = ensure_contrast(self.accent_text, &backgrounds, text);
        // Accent fills carry labels and also mark progress and selection, so
        // they need contrast with both. Flip the label color if one fill
        // cannot satisfy both with the preferred label.
        let other = if relative_luminance(self.on_accent) > 0.5 {
            rgb(0x000000)
        } else {
            rgb(0xffffff)
        };
        let fill_for = |label: Rgba| {
            let fill = ensure_contrast(self.accent, &[label], text);
            let fill = ensure_contrast(fill, &backgrounds, GRAPHIC_CONTRAST);
            (contrast_ratio(label, fill) >= text).then_some((fill, label))
        };
        if let Some((fill, label)) = fill_for(self.on_accent).or_else(|| fill_for(other)) {
            self.accent = fill;
            self.on_accent = label;
        } else {
            self.accent = ensure_contrast(self.accent, &[self.on_accent], text);
        }
        // Fluent draws a high-contrast primary-color focus visual. Geist's
        // ring is always blue (blue-700, or blue-900 in dark mode). Raycast's
        // is neutral, 30% of the text color, raised here to 3:1. The other
        // styles, Kumo's `ring-kumo-brand` among them, tint it with the accent.
        self.focus_ring = match self.style {
            Style::Windows => self.text,
            Style::Mac => ensure_contrast(
                Rgba {
                    a: 0.3,
                    ..self.text
                },
                &backgrounds,
                GRAPHIC_CONTRAST,
            ),
            Style::Vercel => ensure_contrast(
                rgb(if self.dark { 0x52a8ff } else { 0x0072f5 }),
                &backgrounds,
                GRAPHIC_CONTRAST,
            ),
            _ => ensure_contrast(self.accent, &backgrounds, GRAPHIC_CONTRAST),
        };
    }

    /// Opaque page backgrounds that text and controls sit on.
    pub fn backgrounds(&self) -> [Rgba; 4] {
        [
            self.window,
            self.sidebar,
            composite(self.surface, self.window),
            self.popover,
        ]
    }

    /// Raises text and borders to WCAG AAA text contrast and solid outlines.
    pub fn raise_contrast(&mut self) {
        self.high_contrast = true;
        self.text = if self.dark {
            rgb(0xffffff)
        } else {
            rgb(0x000000)
        };
        self.border = Rgba {
            a: 0.6,
            ..self.text
        };
        self.selection = self.accent_tint(0.35);
        self.control_hover = Rgba {
            a: 0.22,
            ..self.text
        };
        self.meet_contrast(HIGH_TEXT_CONTRAST);
    }

    fn base(style: Style, dark: bool) -> Self {
        let (radius, card_radius, window_radius, titlebar_height, sidebar_width) = match style {
            // Raycast on macOS: 8 px control corners and 12 px cards (its
            // radius levels 2 and 3), and the 20 pt window corners every
            // macOS 27 app shares.
            Style::Mac => (8., 12., 20., 52., 208.),
            Style::Windows => (4., 8., 8., 40., 232.),
            Style::Gnome => (6., 12., 12., 46., 220.),
            // Kumo: rounded-lg controls and cards, a 48 px breadcrumb bar,
            // and a 16.25rem sidebar.
            Style::Cloudflare => (8., 8., 12., 48., 260.),
            // Geist: --geist-radius 6 px, 12 px raised materials.
            Style::Vercel => (6., 12., 12., 48., 240.),
            // Linear: 6 px controls, 8 px cards, a 232 px sidebar.
            Style::Linear => (6., 8., 12., 44., 232.),
            // Lemon UI: --radius 6 px, --radius-lg 10 px, a 215 px navbar.
            Style::PostHog => (6., 10., 10., 40., 215.),
        };
        let text_size = match style {
            Style::Mac | Style::Linear => 13.,
            _ => 14.,
        };
        Self {
            style,
            dark,
            font: "Inter".into(),
            mono: "Geist Mono".into(),
            text_size,
            text_scale: 1.,
            high_contrast: false,
            reduce_motion: false,
            reduce_transparency: false,
            spec: Spec::of(style),
            window: rgb(0),
            chrome: rgb(0),
            sidebar: rgb(0),
            glass_ink: SidebarInk {
                text: rgb(0),
                muted: rgb(0),
                icon: rgb(0),
            },
            surface: rgb(0),
            popover: rgb(0),
            control: rgb(0),
            control_hover: rgb(0),
            selection: rgb(0),
            inset: rgb(0),
            border: rgb(0),
            hairline: rgb(0),
            text: rgb(0),
            muted: rgb(0),
            accent: rgb(0),
            on_accent: rgb(0),
            accent_text: rgb(0),
            focus_ring: rgb(0),
            danger: rgb(if dark { 0xff6b6b } else { 0xc42b1c }),
            radius,
            card_radius,
            window_radius,
            titlebar_height,
            sidebar_width,
        }
    }

    /// A text size from the style's type ramp, scaled to the user's choice.
    pub fn font(&self, size: f32) -> Pixels {
        px((size * self.text_scale * 2.).round() / 2.)
    }

    /// A label, heading, or menu item in the style's capitalization.
    pub fn case(&self, text: impl Into<SharedString>) -> SharedString {
        let text = text.into();
        if self.style.sentence_case() && crate::i18n::is_english() {
            sentence_case(&text).into()
        } else {
            text
        }
    }

    /// The accent at a reduced opacity, for tinted backgrounds.
    pub fn accent_tint(&self, alpha: f32) -> Rgba {
        Rgba {
            a: alpha,
            ..self.accent
        }
    }

    /// A list row or sidebar row under the pointer. Raycast tints it half
    /// as much as the current row (5% and 10% of the text color). The other
    /// styles hover with their selection color.
    pub fn row_hover(&self) -> Rgba {
        if self.style == Style::Mac && !self.high_contrast {
            Rgba {
                a: 0.05,
                ..self.text
            }
        } else {
            self.selection
        }
    }

    /// The outline of a menu, dialog, or tooltip. Raycast's panels have a
    /// 1 px inset ring at 20% of the text color (`--shadow-panel-border`).
    /// High contrast keeps the raised border.
    pub fn panel_edge(&self) -> Rgba {
        if self.style == Style::Mac && !self.high_contrast {
            Rgba {
                a: 0.2,
                ..self.text
            }
        } else {
            self.border
        }
    }
}

/// Colors for a button drawn on a frame. See [`Theme::button_frame`].
#[derive(Clone, Copy)]
pub struct ButtonFrame {
    pub face: Rgba,
    pub label: Rgba,
    pub border: Rgba,
    pub border_hover: Rgba,
    /// The edge shown below the face.
    pub frame: Rgba,
}

/// WCAG AA contrast for normal-size text.
pub const TEXT_CONTRAST: f32 = 4.5;
/// WCAG AAA contrast, used by the high-contrast option.
pub const HIGH_TEXT_CONTRAST: f32 = 7.;
/// WCAG contrast for focus indicators and other meaningful graphics.
pub const GRAPHIC_CONTRAST: f32 = 3.;

/// Names that keep their capitals in sentence case.
const NAMES: &[&str] = &[
    "Flick",
    "Flicks",
    "Mac",
    "Trash",
    "Finder",
    "Tailscale",
    "Windows",
    "Linux",
    "Internet Archive",
    "Live Text",
    "Night Shift",
    "Now Playing",
    "Picture in Picture",
];

/// "Recently Added" becomes "Recently added". The first word, names, and
/// words that are not simply capitalized (macOS, HDR, OpenSubtitles) keep
/// their case.
pub fn sentence_case(text: &str) -> String {
    fn letters(word: &str) -> &str {
        word.trim_end_matches(|c: char| !c.is_alphanumeric())
    }
    let words: Vec<&str> = text.split(' ').collect();
    let mut keep = vec![false; words.len()];
    for name in NAMES {
        let parts: Vec<&str> = name.split(' ').collect();
        for start in 0..words.len().saturating_sub(parts.len() - 1) {
            let span = start..start + parts.len();
            if words[span.clone()]
                .iter()
                .zip(&parts)
                .all(|(word, part)| letters(word) == *part)
            {
                keep[span].fill(true);
            }
        }
    }
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            let mut chars = word.chars();
            let plain = chars.next().is_some_and(|c| c.is_uppercase())
                && letters(chars.as_str())
                    .chars()
                    .all(|c| !c.is_alphabetic() || c.is_lowercase());
            if index == 0 || keep[index] || !plain {
                (*word).to_owned()
            } else {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|c| c.to_lowercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `a` mixed with `amount` of `b`, as CSS `color-mix` does in sRGB.
pub fn mix(a: Rgba, b: Rgba, amount: f32) -> Rgba {
    let lerp = |x: f32, y: f32| x + (y - x) * amount;
    Rgba {
        r: lerp(a.r, b.r),
        g: lerp(a.g, b.g),
        b: lerp(a.b, b.b),
        a: lerp(a.a, b.a),
    }
}

/// `fg` drawn over an opaque `bg`.
pub fn composite(fg: Rgba, bg: Rgba) -> Rgba {
    let mix = |f: f32, b: f32| f * fg.a + b * (1. - fg.a);
    Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.,
    }
}

/// WCAG 2 relative luminance of an opaque color.
fn relative_luminance(color: Rgba) -> f32 {
    let channel = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG 2 contrast ratio of `fg`, composited over opaque `bg`, against `bg`.
pub fn contrast_ratio(fg: Rgba, bg: Rgba) -> f32 {
    let (a, b) = (
        relative_luminance(composite(fg, bg)),
        relative_luminance(bg),
    );
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color` unchanged if it reaches `target` against every background, or
/// else made opaque and moved away from the backgrounds' lightness until it
/// does. Hue and saturation are kept.
fn ensure_contrast(color: Rgba, backgrounds: &[Rgba], target: f32) -> Rgba {
    let passes = |c: Rgba| {
        backgrounds
            .iter()
            .all(|bg| contrast_ratio(c, *bg) >= target)
    };
    if passes(color) {
        return color;
    }
    let Some(first) = backgrounds.first() else {
        return color;
    };
    let dark_backgrounds = backgrounds
        .iter()
        .map(|bg| relative_luminance(*bg))
        .sum::<f32>()
        / backgrounds.len() as f32
        <= 0.18;
    let mut hsla = Hsla::from(composite(color, *first));
    for _ in 0..100 {
        hsla.l = if dark_backgrounds {
            (hsla.l + 0.01).min(1.)
        } else {
            (hsla.l - 0.01).max(0.)
        };
        let candidate = Rgba::from(hsla);
        if passes(candidate) || hsla.l <= 0. || hsla.l >= 1. {
            return candidate;
        }
    }
    Rgba::from(hsla)
}

fn luminance(color: u32) -> f32 {
    let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.;
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_defaults_follow_the_system() {
        let appearance: Appearance = serde_json::from_str("{}").unwrap();
        assert_eq!(appearance, Appearance::default());
        assert_eq!(appearance.style.resolve(), Style::native());
    }

    #[test]
    fn appearance_round_trips() {
        let appearance = Appearance {
            language: crate::i18n::Language::Japanese,
            style: StyleChoice::Gnome,
            scheme: SchemeChoice::Light,
            accent: Some(0x3fa34d),
            autohide_controls: false,
            autoplay_next: false,
            text_scale: 1.25,
            contrast: ContrastChoice::High,
            motion: MotionChoice::Reduced,
            show_labels: true,
            subtitles: SubtitleStyle {
                scale: 1.5,
                color: 0xffe14d,
                background: SubtitleBackground::Box,
                position: 90,
                font: "Avenir Next".into(),
                outline: 1.5,
                shadow: true,
                override_styled: true,
                encoding: "cp1256".into(),
            },
        };
        let json = serde_json::to_string(&appearance).unwrap();
        assert!(json.contains("\"gnome\""));
        assert_eq!(
            serde_json::from_str::<Appearance>(&json).unwrap(),
            appearance
        );
    }

    fn test_fonts() -> Fonts {
        Fonts {
            windows: "Inter".into(),
            gnome: "Inter".into(),
            posthog: "Inter".into(),
            mono: "Geist Mono".into(),
        }
    }

    const STYLES: [Style; 7] = [
        Style::Mac,
        Style::Windows,
        Style::Gnome,
        Style::Cloudflare,
        Style::Vercel,
        Style::Linear,
        Style::PostHog,
    ];

    #[test]
    fn company_styles_round_trip() {
        for (choice, name, style) in [
            (StyleChoice::Cloudflare, "cloudflare", Style::Cloudflare),
            (StyleChoice::Vercel, "vercel", Style::Vercel),
            (StyleChoice::Linear, "linear", Style::Linear),
            (StyleChoice::PostHog, "posthog", Style::PostHog),
        ] {
            let json = serde_json::to_string(&choice).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            assert_eq!(serde_json::from_str::<StyleChoice>(&json).unwrap(), choice);
            assert_eq!(choice.resolve(), style);
            assert!(style.is_company());
        }
        assert!(!StyleChoice::System.resolve().is_company());
    }

    #[test]
    fn company_styles_keep_their_tokens_fonts_and_icons() {
        let fonts = test_fonts();
        let vercel = Theme::new(Style::Vercel, false, None, &fonts);
        // Geist: gray-1000 fills, blue-900 links, a blue-700 focus ring.
        assert_eq!(vercel.accent, rgb(0x171717));
        assert_eq!(vercel.accent_text, rgb(0x0068d6));
        assert_eq!(vercel.focus_ring, rgb(0x0072f5));
        assert_eq!(vercel.font, SharedString::from("Geist"));
        assert_eq!(vercel.mono, SharedString::from("Geist Mono"));
        assert_eq!(vercel.spec.page_title, 32.);
        // A chosen accent is used for links too, as in the platform styles.
        let pink = Theme::new(Style::Vercel, false, Some(0xe2508f), &fonts);
        assert_eq!(
            pink.accent_text,
            ensure_contrast(rgb(0xe2508f), &pink.backgrounds(), TEXT_CONTRAST)
        );
        let linear = Theme::new(Style::Linear, true, None, &fonts);
        assert_eq!(linear.accent, rgb(0x5e6ad2));
        assert_eq!(linear.accent_text, rgb(0x828fff));
        assert_eq!(linear.font, SharedString::from("Inter"));
        assert_eq!(linear.text_size, 13.);
        let cloudflare = Theme::new(Style::Cloudflare, true, None, &fonts);
        assert_eq!(cloudflare.accent, rgb(0x0462e6));
        assert_eq!(cloudflare.focus_ring, cloudflare.accent);
        assert_eq!(cloudflare.sidebar_width, 260.);
        assert_eq!(cloudflare.spec.page_title, 30.);
        let posthog = Theme::new(Style::PostHog, true, None, &fonts);
        assert_eq!(posthog.accent, rgb(0xf8be2a));
        assert!(posthog.button_frame(true).is_some());
        assert!(linear.button_frame(true).is_none());
        assert_eq!(Style::Cloudflare.icons(), IconSet::Phosphor);
        assert_eq!(Style::PostHog.icons(), IconSet::PostHog);
        assert_eq!(Style::Mac.icons(), IconSet::Default);
    }

    #[test]
    fn sentence_case_keeps_names_and_acronyms() {
        for (from, to) in [
            ("Recently Added", "Recently added"),
            ("Add Folder…", "Add folder…"),
            ("Delete File…", "Delete file…"),
            ("Keyboard Shortcuts", "Keyboard shortcuts"),
            ("Move to Trash", "Move to Trash"),
            ("Quit Flick", "Quit Flick"),
            ("Picture in Picture", "Picture in Picture"),
            ("Enter Picture in Picture", "Enter Picture in Picture"),
            (
                "Could not update Now Playing",
                "Could not update Now Playing",
            ),
            ("Copy Text in Frame", "Copy text in frame"),
            ("Load Audio File…", "Load audio file…"),
            ("Open in IINA", "Open in IINA"),
            (
                "Add an OpenSubtitles API Key",
                "Add an OpenSubtitles API key",
            ),
            ("Kept from Mac mini", "Kept from Mac mini"),
            ("Home", "Home"),
            ("", ""),
        ] {
            assert_eq!(sentence_case(from), to, "{from}");
        }
        let fonts = test_fonts();
        let vercel = Theme::new(Style::Vercel, false, None, &fonts);
        let mac = Theme::new(Style::Mac, false, None, &fonts);
        assert_eq!(vercel.case("All Videos"), SharedString::from("All videos"));
        assert_eq!(mac.case("All Videos"), SharedString::from("All Videos"));
        assert!(Style::Cloudflare.sentence_case() && !Style::Linear.sentence_case());
    }

    /// The macOS style uses Raycast's sizes, with macOS 27's switch and
    /// window corners. Windows and GNOME keep the sizes their controls used
    /// before they moved into [`Spec`].
    #[test]
    fn platform_specs_are_unchanged() {
        let mac = Spec::of(Style::Mac);
        assert_eq!(
            (
                mac.button,
                mac.switch,
                mac.nav,
                mac.checkbox,
                mac.menu_radius
            ),
            (
                (32., 12.),
                (54., 24., 20.),
                (28., 8., 10., 16.),
                (14., 4.),
                12.
            )
        );
        let mac = Theme::new(Style::Mac, false, None, &test_fonts());
        assert_eq!(
            (mac.radius, mac.card_radius, mac.window_radius),
            (8., 12., 20.)
        );
        let windows = Spec::of(Style::Windows);
        assert_eq!(
            (windows.button, windows.row, windows.checkbox),
            ((32., 14.), (16., 12., 64.), (20., 4.))
        );
        let gnome = Spec::of(Style::Gnome);
        assert_eq!(
            (gnome.switch, gnome.row, gnome.icon_button),
            ((46., 26., 22.), (14., 10., 56.), 34.)
        );
    }

    /// Every style, scheme, and accent meets WCAG AA for text, and 3:1 for
    /// the focus ring, in both normal and high-contrast modes.
    #[test]
    fn palettes_meet_wcag_aa() {
        let fonts = test_fonts();
        let accents = std::iter::once(None).chain(accents().into_iter().map(|(_, c)| Some(c)));
        for style in STYLES {
            for dark in [false, true] {
                for accent in accents.clone() {
                    for high in [false, true] {
                        let mut t = Theme::new(style, dark, accent, &fonts);
                        let target = if high {
                            t.raise_contrast();
                            HIGH_TEXT_CONTRAST
                        } else {
                            TEXT_CONTRAST
                        };
                        let case = format!("{style:?} dark={dark} accent={accent:x?} high={high}");
                        for primary in [false, true] {
                            if let Some(frame) = t.button_frame(primary) {
                                let label = contrast_ratio(frame.label, frame.face);
                                assert!(label >= target, "{case}: button {primary} {label:.2}");
                            }
                        }
                        for bg in t.backgrounds() {
                            for (name, fg) in [
                                ("text", t.text),
                                ("muted", t.muted),
                                ("link", t.accent_text),
                            ] {
                                let ratio = contrast_ratio(fg, bg);
                                assert!(ratio >= target, "{case}: {name} {ratio:.2}");
                            }
                            let ring = contrast_ratio(t.focus_ring, bg);
                            assert!(ring >= GRAPHIC_CONTRAST, "{case}: ring {ring:.2}");
                            let fill = contrast_ratio(t.accent, bg);
                            assert!(fill >= GRAPHIC_CONTRAST, "{case}: accent fill {fill:.2}");
                        }
                        let label = contrast_ratio(t.on_accent, t.accent);
                        assert!(label >= target, "{case}: accent label {label:.2}");
                    }
                }
            }
        }
    }

    /// The macOS style on macOS blurs the desktop behind the window and
    /// lets it show only through the sidebar. Other styles and other
    /// systems keep the opaque window they had.
    #[test]
    fn mac_style_shows_the_desktop_through_its_sidebar() {
        let fonts = test_fonts();
        for dark in [false, true] {
            let mac = Theme::new(Style::Mac, dark, None, &fonts);
            assert_eq!(mac.backdrop_on(true, true), Backdrop::SidebarGlass);
            assert_eq!(
                Backdrop::SidebarGlass.window_background(),
                gpui::WindowBackgroundAppearance::Blurred
            );
            let (fill, ink) = mac.sidebar_look(Backdrop::SidebarGlass, true);
            assert_eq!(fill, SidebarMaterial::of(dark).tint());
            assert!(fill.a > 0.75 && fill.a < 0.95, "translucent: {}", fill.a);
            assert_eq!(ink, mac.glass_ink);
            // Windows and Linux keep their window background.
            assert_eq!(mac.backdrop_on(false, true), Backdrop::Opaque);
            for style in STYLES.into_iter().filter(|style| *style != Style::Mac) {
                let other = Theme::new(style, dark, None, &fonts);
                assert_eq!(other.backdrop_on(true, true), Backdrop::Opaque, "{style:?}");
                assert_eq!(
                    other.sidebar_look(Backdrop::Opaque, true),
                    (
                        other.sidebar,
                        SidebarInk {
                            text: other.text,
                            muted: other.muted,
                            icon: other.accent,
                        }
                    ),
                    "{style:?}"
                );
            }
        }
    }

    /// Reduce transparency, high contrast, the player, onboarding, and an
    /// inactive window all get the opaque sidebar: macOS 27's in light
    /// mode, Raycast's in dark mode.
    #[test]
    fn glass_falls_back_to_the_opaque_sidebar() {
        let fonts = test_fonts();
        for dark in [false, true] {
            let mac = Theme::new(Style::Mac, dark, None, &fonts);
            // The player and onboarding are not the library.
            assert_eq!(mac.backdrop_on(true, false), Backdrop::Opaque);
            let mut reduced = mac.clone();
            reduced.reduce_transparency = true;
            assert_eq!(reduced.backdrop_on(true, true), Backdrop::Opaque);
            let mut high = mac.clone();
            high.raise_contrast();
            assert_eq!(high.backdrop_on(true, true), Backdrop::Opaque);
            assert_eq!(
                Backdrop::Opaque.window_background(),
                gpui::WindowBackgroundAppearance::Opaque
            );
            let opaque = rgb(if dark { 0x232323 } else { 0xf3f3f3 });
            let (fill, ink) = mac.sidebar_look(Backdrop::Opaque, true);
            assert_eq!(fill, opaque);
            assert_eq!(
                (ink.text, ink.muted, ink.icon),
                (mac.text, mac.muted, mac.accent)
            );
            // An inactive window's glass sidebar is solid, as Finder's is,
            // and keeps its colors so nothing changes but the fill.
            let (fill, ink) = mac.sidebar_look(Backdrop::SidebarGlass, false);
            assert_eq!((fill, ink), (opaque, mac.glass_ink));
        }
    }

    /// The material's arithmetic reproduces its measured layers: the fill
    /// over the desktop, then the tone as a floor (dark) or ceiling (light),
    /// then Raycast's 30% black in dark mode. Flick's one-color tint gives
    /// the same result over black and white and stays close between them.
    #[test]
    fn sidebar_material_follows_its_measured_layers() {
        let gray = |c: Rgba, v: f32| (c.r - v).abs() < 0.002 && c.r == c.g && c.g == c.b;
        let (black, white) = (rgb(0x000000), rgb(0xffffff));
        assert!(gray(SidebarMaterial::DARK.over(black), 0.14 * 0.7));
        assert!(gray(
            SidebarMaterial::DARK.over(white),
            (0.8 * 0.1569 + 0.2) * 0.7
        ));
        assert!(gray(SidebarMaterial::LIGHT.over(white), 0.915));
        assert!(gray(SidebarMaterial::LIGHT.over(black), 0.84 * 0.9647));
        for material in [SidebarMaterial::DARK, SidebarMaterial::LIGHT] {
            let tint = material.tint();
            for v in 0..=255 {
                let desktop = rgb(v * 0x010101);
                let (ours, apple) = (composite(tint, desktop), material.over(desktop));
                let limit = if v == 0 || v == 255 { 0.001 } else { 0.037 };
                assert!((ours.r - apple.r).abs() < limit, "{material:?} {v}");
            }
            let range = material.range();
            assert!(gray(range[0], material.over(black).r));
            assert!(gray(range[32], material.over(white).r));
        }
    }

    /// Sidebar text, section headings, and icons reach WCAG AA (4.5:1 for
    /// text, 3:1 for icons) over the sidebar's tint on a black desktop, a
    /// white one, and every gray between, and over the solid sidebar of an
    /// inactive window, on plain rows and on the current or hovered row,
    /// for every accent.
    #[test]
    fn glass_sidebar_meets_wcag_aa_over_black_and_white_desktops() {
        let fonts = test_fonts();
        let accents = std::iter::once(None).chain(accents().into_iter().map(|(_, c)| Some(c)));
        for dark in [false, true] {
            for accent in accents.clone() {
                let t = Theme::new(Style::Mac, dark, accent, &fonts);
                let (tint, ink) = t.sidebar_look(Backdrop::SidebarGlass, true);
                let desktops = [rgb(0x000000), rgb(0xffffff)]
                    .into_iter()
                    .chain((0..=255).map(|v| rgb(v * 0x010101)));
                // The last is the solid sidebar of an inactive window.
                for plain in desktops
                    .map(|desktop| composite(tint, desktop))
                    .chain([t.sidebar])
                {
                    for (row, bg) in [("plain", plain), ("current", composite(t.selection, plain))]
                    {
                        let case =
                            format!("dark={dark} accent={accent:x?} sidebar={plain:?} {row}");
                        let text = contrast_ratio(ink.text, bg);
                        assert!(text >= TEXT_CONTRAST, "{case}: text {text:.2}");
                        let muted = contrast_ratio(ink.muted, bg);
                        assert!(muted >= TEXT_CONTRAST, "{case}: heading {muted:.2}");
                        let icon = contrast_ratio(ink.icon, bg);
                        assert!(icon >= GRAPHIC_CONTRAST, "{case}: icon {icon:.2}");
                    }
                }
            }
        }
    }

    /// The macOS style follows Raycast: Inter, a neutral focus ring that
    /// still reaches 3:1, rows that hover at half the current row's tint,
    /// and panels outlined at 20% of the text color.
    #[test]
    fn mac_style_follows_raycast() {
        let fonts = test_fonts();
        for dark in [false, true] {
            let mac = Theme::new(Style::Mac, dark, None, &fonts);
            assert_eq!(mac.font, SharedString::from("Inter"));
            let ring = Hsla::from(mac.focus_ring);
            assert!(ring.s < 0.01, "neutral ring: {ring:?}");
            for bg in mac.backgrounds() {
                assert!(contrast_ratio(mac.focus_ring, bg) >= GRAPHIC_CONTRAST);
            }
            assert_eq!(
                mac.row_hover(),
                Rgba {
                    a: 0.05,
                    ..mac.text
                }
            );
            assert_eq!(mac.panel_edge(), Rgba { a: 0.2, ..mac.text });
            let mut high = mac.clone();
            high.raise_contrast();
            assert_eq!(high.row_hover(), high.selection);
            assert_eq!(high.panel_edge(), high.border);
        }
        let linear = Theme::new(Style::Linear, true, None, &fonts);
        assert_eq!(linear.row_hover(), linear.selection);
        assert_eq!(linear.focus_ring, linear.accent);
    }

    #[test]
    fn contrast_adjustment_keeps_passing_colors() {
        let white = rgb(0xffffff);
        assert!((contrast_ratio(rgb(0x000000), white) - 21.).abs() < 0.01);
        assert_eq!(ensure_contrast(rgb(0x595959), &[white], 4.5), rgb(0x595959));
        let fixed = ensure_contrast(rgb(0x9a9a9a), &[white], 4.5);
        assert!(contrast_ratio(fixed, white) >= 4.5);
        assert!(fixed.r < 0.6);
    }

    #[test]
    fn appearance_values_are_clamped() {
        let mut appearance: Appearance = serde_json::from_str(
            r#"{"text_scale":9,"accent":4294967295,"subtitles":{"scale":-1,"color":4278190335,"position":3}}"#,
        )
        .unwrap();
        appearance.sanitize();
        assert_eq!(appearance.text_scale, TEXT_SCALE.1);
        assert_eq!(appearance.accent, Some(0xffffff));
        assert_eq!(appearance.subtitles.scale, SUBTITLE_SCALE.0);
        assert_eq!(appearance.subtitles.color, 0x0000ff);
        assert_eq!(appearance.subtitles.position, SUBTITLE_POSITION.0);
        let mut nan = Appearance {
            text_scale: f32::NAN,
            ..Appearance::default()
        };
        nan.sanitize();
        assert_eq!(nan.text_scale, 1.);
    }

    #[test]
    fn subtitle_styles_map_to_mpv_properties() {
        let style = SubtitleStyle {
            scale: 1.5,
            color: 0xffe14d,
            background: SubtitleBackground::Box,
            position: 90,
            ..Default::default()
        };
        let properties = style.properties();
        assert!(properties.contains(&("sub-scale", "1.50".into())));
        assert!(properties.contains(&("sub-color", "#FFE14D".into())));
        assert!(properties.contains(&("sub-border-style", "background-box".into())));
        assert!(properties.contains(&("sub-back-color", "#B3000000".into())));
        assert!(properties.contains(&("sub-font", "sans-serif".into())));
        assert!(properties.contains(&("sub-ass-override", "scale".into())));
        assert!(properties.contains(&("sub-codepage", "auto".into())));
        let mut custom = SubtitleStyle {
            font: " Avenir Next ".into(),
            outline: f32::NAN,
            shadow: true,
            override_styled: true,
            encoding: "cp1256".into(),
            ..Default::default()
        };
        custom.sanitize();
        let properties = custom.properties();
        assert!(properties.contains(&("sub-font", "Avenir Next".into())));
        assert!(properties.contains(&("sub-outline-size", "3".into())));
        assert!(properties.contains(&("sub-shadow-offset", "2".into())));
        assert!(properties.contains(&("sub-back-color", "#99000000".into())));
        assert!(properties.contains(&("sub-ass-override", "force".into())));
        assert!(properties.contains(&("sub-codepage", "cp1256".into())));
    }

    #[test]
    fn text_scale_rounds_to_half_pixels() {
        let mut theme = Theme::new(Style::Mac, false, None, &test_fonts());
        assert_eq!(theme.font(13.), px(13.));
        theme.text_scale = 1.25;
        assert_eq!(theme.font(13.), px(16.5));
    }

    #[test]
    fn light_accents_use_dark_text() {
        assert!(luminance(0xd9a400) > 0.55);
        assert!(luminance(0x2f7cf6) < 0.55);
    }
}
