//! Window chrome and controls drawn in the selected platform style.

use super::{overlays_ui::DialogMotion, *};
use gpui::{
    AnyElement, App, BoxShadow, CursorStyle, Decorations, FontWeight, HitboxBehavior, Hsla,
    ResizeEdge, Rgba, Tiling, WindowControlArea, anchored, deferred, hsla, linear_color_stop,
    linear_gradient, point, transparent_black,
};

/// Shadow space around client-decorated Linux windows.
const WINDOW_SHADOW: f32 = 10.;

/// A slider's change handler.
type ValueAction = dyn Fn(&mut Flick, f32, &mut Window, &mut Context<Flick>);

/// Space between a control and its keyboard focus ring.
const RING_GAP: f32 = 2.;

/// Apple's minimum comfortable hit target. Small icon buttons keep their
/// visual size and extend their hit area toward it.
const MIN_HIT_TARGET: f32 = 44.;

pub(super) fn h_flex() -> Div {
    div().flex().flex_row().items_center()
}

pub(super) fn v_flex() -> Div {
    div().flex().flex_col()
}

/// Whether Flick draws minimize, maximize, and close itself.
pub(super) fn draws_window_controls(window: &Window) -> bool {
    !cfg!(target_os = "macos")
        && (cfg!(target_os = "windows")
            || matches!(window.window_decorations(), Decorations::Client { .. }))
}

/// Pressed and selected fill for toggles.
pub(super) fn pressed(t: &Theme) -> Rgba {
    match t.style {
        // macOS 27 darkens the chosen segment instead of raising it.
        Style::Mac if t.dark => rgba(0xffffff30),
        Style::Mac => rgba(0x00000030),
        // The company styles raise the chosen segment onto the card color.
        Style::Cloudflare | Style::PostHog => t.surface,
        Style::Linear if t.dark => rgb(0x28282c),
        Style::Linear => rgb(0xffffff),
        Style::Vercel => t.inset,
        _ => Rgba {
            a: if t.dark { 0.24 } else { 0.18 },
            ..t.text
        },
    }
}

/// macOS 27's Liquid Glass on toolbar items, the toolbar search field, and
/// menus: a fill a step off the toolbar inside a darker edge. In dark mode
/// they follow Raycast's input fields instead: white 5% over the window
/// inside a white 10% edge. GPUI 0.2.2 cannot blur what lies behind an
/// element, so the fill is opaque.
pub(super) struct Glass {
    pub fill: Rgba,
    pub edge: Rgba,
}

pub(super) fn glass(t: &Theme) -> Glass {
    let (fill, edge) = if t.dark {
        (rgb(0x232323), rgba(0xffffff1a))
    } else {
        (rgb(0xf3f3f3), rgb(0xd6d6d6))
    };
    Glass {
        fill,
        // High contrast keeps the raised border, which meets 3:1.
        edge: if t.high_contrast { t.border } else { edge },
    }
}

/// A card's More button covers its poster's badge corner while it shows:
/// whenever `group` is hovered, and always while `hidden` (keyboard focus,
/// or the card's menu is open).
pub(super) struct BadgeYield {
    pub group: SharedString,
    pub hidden: bool,
}

/// Height of a macOS 27 toolbar glass capsule, including its edge.
pub(super) const GLASS_HEIGHT: f32 = 38.;

/// macOS 27's Liquid Glass over video: a dark, translucent fill with a
/// bright rim, inside a darkened edge drawn as a 1 pt ring.
pub(super) fn video_glass<E: Styled>(el: E) -> E {
    el.bg(rgba(0x1e1e1ec7))
        .border_1()
        .border_color(rgba(0xffffff2e))
        .shadow(vec![
            shadow(rgba(0x00000066), 0., 0., 1.),
            shadow(rgba(0x00000040), 8., 24., 0.),
        ])
}

/// A row of toolbar items on one glass capsule.
pub(super) fn glass_group(t: &Theme) -> Div {
    let glass = glass(t);
    h_flex()
        .flex_none()
        .h(px(GLASS_HEIGHT))
        .rounded_full()
        .bg(glass.fill)
        .border_1()
        .border_color(glass.edge)
}

/// How a text button looks in each style.
pub(super) struct ButtonLook {
    pub fg: Rgba,
    bg: gpui::Background,
    hover: gpui::Background,
    border: Option<(Rgba, Option<Rgba>)>,
    shadows: Vec<BoxShadow>,
    weight: Option<FontWeight>,
    press: Press,
}

/// How a text button looks while the pointer holds it down. GPUI applies
/// `.active()` instantly, which is the feedback a press needs.
#[derive(Default)]
struct Press {
    bg: Option<Rgba>,
    fg: Option<Rgba>,
    shadows: Option<Vec<BoxShadow>>,
}

pub(super) fn shadow(color: Rgba, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color: color.into(),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
    }
}

/// Raycast's panel shadow (`--shadow-panel-shadow`): three tight steps
/// that lift the edge, then two wide, faint blurs.
pub(super) fn panel_shadow() -> Vec<BoxShadow> {
    vec![
        shadow(rgba(0x0000000d), 1., 1., -1.),
        shadow(rgba(0x0000000d), 4., 2., -3.),
        shadow(rgba(0x0000000d), 8., 4., -6.),
        shadow(rgba(0x0000001a), 12., 40., -12.),
        shadow(rgba(0x00000033), 24., 64., -24.),
    ]
}

pub(super) fn button_look(t: &Theme, primary: bool) -> ButtonLook {
    ButtonLook {
        press: press_look(t, primary),
        ..resting_look(t, primary)
    }
}

/// A step past hover for the translucent fills of the platform styles.
fn deepen(color: Rgba) -> Rgba {
    Rgba {
        a: (color.a * 1.8).min(1.),
        ..color
    }
}

/// A pressed primary fill: `fill` moved `amount` toward black or white,
/// whichever is farther from its `label`, so a press can only raise the
/// label's contrast above the theme's target, never drop below it.
fn press_fill(fill: Rgba, label: Rgba, amount: f32) -> Rgba {
    let (black, white) = (rgb(0x000000), rgb(0xffffff));
    let away = if crate::theme::contrast_ratio(label, black)
        > crate::theme::contrast_ratio(label, white)
    {
        black
    } else {
        white
    };
    crate::theme::mix(fill, away, amount)
}

/// Whether `label` keeps the theme's text contrast on `fill` drawn over
/// every page background.
fn legible(t: &Theme, label: Rgba, fill: Rgba) -> bool {
    let target = if t.high_contrast {
        crate::theme::HIGH_TEXT_CONTRAST
    } else {
        crate::theme::TEXT_CONTRAST
    };
    t.backgrounds()
        .iter()
        .all(|bg| crate::theme::contrast_ratio(label, crate::theme::composite(fill, *bg)) >= target)
}

/// Each style's pressed button, kept legible: where a style's pressed fill
/// would take its label under the theme's text contrast (high contrast's
/// 7:1 on a deepened translucent fill), it steps back toward the resting
/// fill only as far as it must.
fn press_look(t: &Theme, primary: bool) -> Press {
    let mut press = styled_press(t, primary);
    let Some(pressed) = press.bg else {
        return press;
    };
    let resting_label = if primary { t.on_accent } else { t.text };
    let rest = match (primary, t.style) {
        (true, _) => t.accent,
        (false, Style::Cloudflare | Style::Vercel) => t.surface,
        (false, _) => t.control,
    };
    let fill_for = |label: Rgba| {
        (0..=10)
            .map(|step| crate::theme::mix(pressed, rest, step as f32 / 10.))
            .find(|fill| legible(t, label, *fill))
    };
    // A pressed label that can't stay legible at all (Fluent's secondary
    // text under high contrast) gives way to the resting label.
    let label = press.fg.unwrap_or(resting_label);
    press.bg = Some(match fill_for(label) {
        Some(fill) => fill,
        None => {
            press.fg = None;
            fill_for(resting_label).unwrap_or(rest)
        }
    });
    press
}

/// Each style's pressed button: a step darker (or deeper) than hover, as
/// macOS, GNOME, and the company styles do, and Lemon UI's face pushed onto
/// its frame. Fluent's own pressed accent button fades its fill and label
/// to about 2.5:1, so Windows steps the fill away from its label instead
/// and keeps the label opaque.
fn styled_press(t: &Theme, primary: bool) -> Press {
    let fill = |bg: Rgba| Press {
        bg: Some(bg),
        ..Press::default()
    };
    match (t.style, primary) {
        (Style::Mac | Style::Gnome, true) => fill(press_fill(t.accent, t.on_accent, 0.18)),
        (Style::Mac | Style::Gnome, false) => fill(deepen(t.control_hover)),
        (Style::Windows, true) => fill(press_fill(t.accent, t.on_accent, 0.14)),
        (Style::Windows, false) => Press {
            bg: Some(if t.dark {
                rgba(0xffffff08)
            } else {
                rgba(0xf9f9f94d)
            }),
            fg: Some(t.muted),
            shadows: None,
        },
        (Style::Cloudflare, true) => fill(press_fill(t.accent, t.on_accent, 0.1)),
        (Style::Cloudflare, false) => fill(crate::theme::mix(t.control_hover, t.text, 0.06)),
        // Geist presses toward the label; a custom accent that can't take
        // that and stay legible steps away from it instead.
        (Style::Vercel, true) => {
            let toward = crate::theme::mix(t.accent, t.on_accent, 0.28);
            fill(if legible(t, t.on_accent, toward) {
                toward
            } else {
                press_fill(t.accent, t.on_accent, 0.18)
            })
        }
        (Style::Vercel, false) => fill(crate::theme::composite(deepen(t.control_hover), t.surface)),
        (Style::Linear, true) => fill(press_fill(t.accent, t.on_accent, 0.12)),
        (Style::Linear, false) => fill(crate::theme::mix(t.control, t.text, 0.11)),
        (Style::PostHog, primary) => Press {
            shadows: t
                .button_frame(primary)
                .map(|frame| vec![shadow(frame.frame, 1., 0., -1.)]),
            ..Press::default()
        },
    }
}

fn resting_look(t: &Theme, primary: bool) -> ButtonLook {
    let plain = |fg: Rgba, bg: Rgba, hover: Rgba| ButtonLook {
        fg,
        bg: bg.into(),
        hover: hover.into(),
        border: None,
        shadows: Vec::new(),
        weight: None,
        press: Press::default(),
    };
    let (fill, fill_hover) = (t.accent, t.accent_tint(0.82));
    match (t.style, primary) {
        (Style::Mac, true) | (Style::Windows, true) => plain(t.on_accent, fill, fill_hover),
        (Style::Gnome, true) => ButtonLook {
            weight: Some(FontWeight::BOLD),
            ..plain(t.on_accent, fill, fill_hover)
        },
        // macOS 27's push buttons are flat, with no bezel shadow.
        (Style::Mac, false) => plain(t.text, t.control, t.control_hover),
        (Style::Windows, false) => ButtonLook {
            border: Some((t.border, None)),
            ..plain(t.text, t.control, t.control_hover)
        },
        (Style::Gnome, false) => ButtonLook {
            weight: Some(FontWeight::BOLD),
            ..plain(t.text, t.control, t.control_hover)
        },
        // Kumo's primary button: a gradient from the brand color mixed
        // with 15% white down to the brand color, inside a ring of the
        // brand mixed with 10% black. Secondary: base fill, line ring,
        // shadow-xs, tint on hover.
        (Style::Cloudflare, true) => {
            let white = rgb(0xffffff);
            let top = crate::theme::mix(t.accent, white, 0.15);
            ButtonLook {
                fg: t.on_accent,
                bg: linear_gradient(
                    180.,
                    linear_color_stop(top, 0.),
                    linear_color_stop(t.accent, 1.),
                ),
                hover: linear_gradient(
                    180.,
                    linear_color_stop(crate::theme::mix(t.accent, white, 0.3), 0.),
                    linear_color_stop(t.accent, 1.),
                ),
                border: Some((crate::theme::mix(t.accent, rgb(0), 0.1), None)),
                shadows: vec![shadow(rgba(0x0000000d), 1., 2., 0.)],
                weight: Some(FontWeight::MEDIUM),
                press: Press::default(),
            }
        }
        (Style::Cloudflare, false) => ButtonLook {
            border: Some((t.border, None)),
            shadows: vec![shadow(rgba(0x0000000d), 1., 2., 0.)],
            weight: Some(FontWeight::MEDIUM),
            ..plain(t.text, t.surface, t.control_hover)
        },
        // Geist: gray-1000 on background-100, or background-100 with a
        // gray-alpha-400 border and gray-alpha-100 on hover.
        (Style::Vercel, true) => ButtonLook {
            weight: Some(FontWeight::MEDIUM),
            ..plain(
                t.on_accent,
                fill,
                crate::theme::mix(t.accent, t.on_accent, 0.15),
            )
        },
        (Style::Vercel, false) => ButtonLook {
            border: Some((t.border, Some(crate::theme::mix(t.border, t.text, 0.25)))),
            weight: Some(FontWeight::MEDIUM),
            ..plain(
                t.text,
                t.surface,
                crate::theme::composite(t.control_hover, t.surface),
            )
        },
        // Linear: indigo, or a translucent fill with a faint border; both
        // with Linear's shadow-tiny.
        (Style::Linear, true) => ButtonLook {
            shadows: vec![shadow(rgba(0x00000017), 1., 1., 0.)],
            weight: Some(FontWeight::MEDIUM),
            ..plain(
                t.on_accent,
                fill,
                crate::theme::mix(t.accent, rgb(0xffffff), 0.1),
            )
        },
        (Style::Linear, false) => ButtonLook {
            border: Some((if t.dark { rgba(0xffffff14) } else { t.border }, None)),
            shadows: vec![shadow(rgba(0x00000017), 1., 1., 0.)],
            weight: Some(FontWeight::MEDIUM),
            ..plain(
                t.text,
                t.control,
                crate::theme::mix(t.control, t.text, 0.06),
            )
        },
        // Lemon UI: a face on a 3 px frame. See `Theme::button_frame`.
        (Style::PostHog, primary) => {
            let frame = t
                .button_frame(primary)
                .expect("PostHog draws framed buttons");
            ButtonLook {
                fg: frame.label,
                bg: frame.face.into(),
                hover: frame.face.into(),
                border: Some((frame.border, Some(frame.border_hover))),
                shadows: vec![shadow(frame.frame, 3., 0., -1.)],
                weight: Some(FontWeight::MEDIUM),
                press: Press::default(),
            }
        }
    }
}

/// A text button's frame: size, padding, fill, border, and shadow.
pub(super) fn button_frame(t: &Theme, el: Stateful<Div>, look: &ButtonLook) -> Stateful<Div> {
    let (height, pad) = t.spec.button;
    let hover = look.hover;
    let border_hover = look.border.and_then(|(_, hover)| hover);
    let (press_bg, press_fg, press_shadows) =
        (look.press.bg, look.press.fg, look.press.shadows.clone());
    el.relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .h(px(height))
        .px(px(pad))
        .rounded(px(t.radius))
        .bg(look.bg)
        .text_color(look.fg)
        .whitespace_nowrap()
        .when_some(look.weight, |d, weight| d.font_weight(weight))
        .when_some(look.border, |d, (color, _)| {
            d.border_1().border_color(color)
        })
        .when(!look.shadows.is_empty(), |d| d.shadow(look.shadows.clone()))
        .hover(move |s| {
            let s = s.bg(hover);
            match border_hover {
                Some(color) => s.border_color(color),
                None => s,
            }
        })
        .active(move |s| {
            let s = match press_bg {
                Some(bg) => s.bg(bg),
                None => s,
            };
            let s = match press_fg {
                Some(fg) => s.text_color(fg),
                None => s,
            };
            match press_shadows {
                Some(shadows) => s.shadow(shadows),
                None => s,
            }
        })
}

/// A text button's look with nothing behind it: no focus, click, hover, or
/// cursor, and no hit area. It takes [`button_frame`]'s base style and
/// leaves out its hover style, which would give it a hit area.
pub(super) fn inert_button(
    t: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    let look = button_look(t, primary);
    let mut framed = button_frame(t, div().id("inert-button"), &look);
    let mut face = div().id(id);
    *face.style() = framed.style().clone();
    face.child(t.case(label))
}

/// The corner radius of one segment, for its focus ring.
pub(super) fn segment_radius(t: &Theme) -> f32 {
    match t.style {
        Style::Linear => 5.,
        Style::Mac => 8.,
        Style::Windows | Style::Vercel => 4.,
        Style::Gnome => 8.,
        Style::Cloudflare | Style::PostHog => 6.,
    }
}

/// The row that holds a segmented control's segments.
pub(super) fn segmented_frame(t: &Theme, row: Div) -> Div {
    match t.style {
        // macOS 27: segments fill the control's full height. The corners
        // are Raycast's 8 px.
        Style::Mac => row.rounded(px(8.)).bg(t.control),
        Style::Windows => row.gap_1(),
        Style::Gnome => row.gap(px(1.)),
        // Kumo's segmented Tabs list: recessed, rounded-lg, a hairline ring.
        Style::Cloudflare => row
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(t.inset)
            .border_1()
            .border_color(t.hairline),
        // Geist's Switch: a gray-alpha-400 ring around 4 px-radius options.
        Style::Vercel => row
            .p(px(3.))
            .gap(px(2.))
            .rounded(px(6.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border),
        Style::Linear => row.p(px(2.)).gap(px(2.)).rounded(px(7.)).bg(t.inset),
        // LemonSegmentedButton: joined secondary buttons on one frame.
        Style::PostHog => {
            let frame = t.button_frame(false).expect("PostHog draws framed buttons");
            row.rounded(px(6.))
                .border_1()
                .border_color(frame.border)
                .shadow(vec![shadow(frame.frame, 3., 0., -1.)])
                .overflow_hidden()
        }
    }
}

/// One segment. `enabled` segments take hover; disabled ones keep the
/// caller's dimmed color.
pub(super) fn segmented_item(
    t: &Theme,
    item: Stateful<Div>,
    on: bool,
    enabled: bool,
    index: usize,
    count: usize,
) -> Stateful<Div> {
    let hover = t.control_hover;
    let (text, muted) = (t.text, t.muted);
    match t.style {
        Style::Mac => item
            .h(px(24.))
            .px_3()
            .rounded(px(8.))
            .when(on, |d| d.bg(pressed(t))),
        Style::Windows => item
            .relative()
            .h(px(34.))
            .px_3()
            .rounded(px(4.))
            .when(enabled, |d| {
                d.text_color(if on { text } else { muted })
                    .hover(move |s| s.bg(hover))
            })
            .when(on, |d| {
                d.font_weight(FontWeight::SEMIBOLD).child(
                    div()
                        .absolute()
                        .bottom(px(2.))
                        .w(px(16.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(t.accent),
                )
            }),
        Style::Gnome => item
            .h(px(34.))
            .px_3()
            .font_weight(FontWeight::BOLD)
            .bg(if on { pressed(t) } else { t.control })
            .when(enabled, |d| d.hover(move |s| s.bg(hover)))
            .when(index == 0, |d| d.rounded_l(px(8.)))
            .when(index + 1 == count, |d| d.rounded_r(px(8.))),
        Style::Cloudflare => item
            .h(px(28.))
            .px(px(10.))
            .rounded(px(6.))
            .text_size(t.font(13.))
            .when(enabled && !on, |d| {
                d.text_color(muted).hover(move |s| s.text_color(text))
            })
            .when(on, |d| {
                d.text_color(text)
                    .font_weight(FontWeight::MEDIUM)
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .shadow_sm()
            }),
        Style::Vercel => item
            .h(px(26.))
            .px_3()
            .rounded(px(4.))
            .font_weight(FontWeight::MEDIUM)
            .when(enabled && !on, |d| {
                d.text_color(muted).hover(move |s| s.text_color(text))
            })
            .when(on, |d| d.text_color(text).bg(t.inset)),
        Style::Linear => item
            .h(px(24.))
            .px(px(10.))
            .rounded(px(5.))
            .text_size(t.font(12.5))
            .font_weight(FontWeight::MEDIUM)
            .when(enabled && !on, |d| {
                d.text_color(muted).hover(move |s| s.text_color(text))
            })
            .when(on, |d| {
                d.text_color(text)
                    .bg(pressed(t))
                    .shadow(vec![shadow(rgba(0x00000017), 1., 1., 0.)])
            }),
        Style::PostHog => {
            let off = if t.dark { rgb(0x1d1f27) } else { rgb(0xf3f4ef) };
            item.h(px(30.))
                .px(px(10.))
                .font_weight(FontWeight::MEDIUM)
                .bg(if on { t.surface } else { off })
                .when(index > 0, |d| d.border_l_1().border_color(t.border))
                .when(enabled, |d| {
                    d.text_color(if on { text } else { muted })
                        .hover(move |s| s.text_color(text))
                })
        }
    }
}

/// A switch's colors and shape. `None` radii are fully rounded.
struct SwitchLook {
    track: Rgba,
    border: Option<Rgba>,
    knob: Rgba,
    knob_shadow: bool,
    radius: Option<f32>,
    knob_radius: Option<f32>,
    /// A knob wider than it is tall, or `None` for a round knob.
    knob_width: Option<f32>,
}

fn switch_look(t: &Theme, on: bool) -> SwitchLook {
    let white = rgb(0xffffff);
    let pill = |track, border, knob, knob_shadow| SwitchLook {
        track,
        border,
        knob,
        knob_shadow,
        radius: None,
        knob_radius: None,
        knob_width: None,
    };
    match (t.style, on) {
        (Style::Windows, true) => pill(t.accent, None, t.on_accent, false),
        (Style::Windows, false) => pill(rgba(0x00000000), Some(t.muted), t.muted, false),
        // macOS 27's switch knob is a 32x20 capsule.
        (Style::Mac, on) => SwitchLook {
            knob_width: Some(32.),
            ..pill(if on { t.accent } else { t.inset }, None, white, true)
        },
        (Style::Gnome, true) => pill(t.accent, None, white, true),
        (Style::Gnome, false) => pill(t.control_hover, None, white, true),
        // Kumo: a rounded-rectangle track with a ring, and a rounded knob.
        (Style::Cloudflare, on) => SwitchLook {
            track: match (on, t.dark) {
                (true, _) => t.accent,
                (false, false) => rgb(0xebebeb),
                (false, true) => t.surface,
            },
            border: Some(if on {
                crate::theme::mix(t.accent, rgb(0), 0.1)
            } else {
                t.hairline
            }),
            knob: match (on, t.dark) {
                (_, false) | (true, true) => white,
                (false, true) => rgb(0xa1a1a1),
            },
            knob_shadow: true,
            radius: Some(6.),
            knob_radius: Some(4.),
            knob_width: None,
        },
        // Geist's Toggle: gray-400 off, blue on, behind a white thumb.
        (Style::Vercel, on) => pill(
            if on {
                t.focus_ring
            } else if t.dark {
                rgb(0x2e2e2e)
            } else {
                rgb(0xd9d9d9)
            },
            Some(if t.dark {
                rgba(0xffffff21)
            } else {
                rgba(0x0000001a)
            }),
            if t.dark { rgba(0xededede6) } else { white },
            true,
        ),
        (Style::Linear, on) => pill(
            if on {
                t.accent
            } else if t.dark {
                rgba(0xffffff1f)
            } else {
                rgb(0xdcdbdd)
            },
            None,
            white,
            true,
        ),
        // LemonSwitch: --color-bg-fill-switch with a border-primary outline,
        // accent when on.
        (Style::PostHog, on) => pill(
            if on {
                t.accent
            } else if t.dark {
                rgb(0x5e616e)
            } else {
                rgb(0xbabcc5)
            },
            Some(t.border),
            if on { t.surface } else { white },
            false,
        ),
    }
}

/// The switch the pointer last toggled, so only that switch slides, and
/// only right after the click. `knob` runs from 0 (off) to 1 (on) and
/// reverses from wherever it is when clicked again mid-slide.
pub(super) struct SwitchSlide {
    id: ElementId,
    generation: u64,
    knob: crate::motion::Fade,
}

impl SwitchSlide {
    /// The slide for a click that turns a switch `on` from the other side,
    /// continuing `previous` if it was still moving the same switch.
    fn toggled(previous: Option<SwitchSlide>, id: ElementId, on: bool, now: Instant) -> Self {
        let target = if on { 1. } else { 0. };
        let (generation, mut knob) = match previous {
            Some(slide) if slide.id == id && slide.knob.running_at(now) => {
                (slide.generation + 1, slide.knob)
            }
            Some(slide) => (slide.generation + 1, crate::motion::Fade::at(1. - target)),
            None => (0, crate::motion::Fade::at(1. - target)),
        };
        knob.retarget_at(target, crate::motion::SWITCH_SLIDE, false, now);
        Self {
            id,
            generation,
            knob,
        }
    }

    /// The slide after a switch is toggled to `on`. A keyboard toggle, or
    /// one with reduced motion, clears any slide, so the switch snaps to
    /// its new state even if the pointer had set it moving.
    fn after_toggle(
        previous: Option<SwitchSlide>,
        id: ElementId,
        on: bool,
        instant: bool,
        now: Instant,
    ) -> Option<Self> {
        (!instant).then(|| Self::toggled(previous, id, on, now))
    }

    /// The knob's progress, 0 (off) to 1 (on), while this slide still moves
    /// switch `id` toward `on`. A switch toggled some other way (a settings
    /// row, a shortcut) has a different target and draws at rest.
    fn progress(&self, id: &ElementId, on: bool) -> Option<f32> {
        let target = if on { 1. } else { 0. };
        (self.id == *id && self.knob.running() && self.knob.target() == target)
            .then(|| self.knob.value())
    }
}

/// `a` blended toward `b` by `p`, with premultiplied alpha, so a fully
/// transparent end (Windows' off track, a ring only one state has) takes
/// the other end's color instead of darkening toward black.
fn blend(a: Rgba, b: Rgba, p: f32) -> Rgba {
    let alpha = a.a + (b.a - a.a) * p;
    if alpha <= 0. {
        return Rgba {
            a: 0.,
            ..crate::theme::mix(a, b, p)
        };
    }
    let channel = |x: f32, y: f32| (x * a.a * (1. - p) + y * b.a * p) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
}

/// A switch drawn `p` of the way from off (0) to on (1). The track, its
/// ring, and the knob's color and position all come from that one value,
/// so a slide reversed mid-way turns back without a jump.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SwitchFrame {
    track: Rgba,
    /// Drawn whenever either state has a ring; transparent where one lacks it.
    border: Option<Rgba>,
    knob: Rgba,
    /// The knob's left edge from the switch's outer edge, ring included.
    knob_x: f32,
}

fn switch_frame(t: &Theme, p: f32) -> SwitchFrame {
    let (off, on) = (switch_look(t, false), switch_look(t, true));
    let clear = |color: Rgba| Rgba { a: 0., ..color };
    let border = match (off.border, on.border) {
        (None, None) => None,
        (from, to) => {
            let from = from.or(to.map(clear)).unwrap_or_default();
            let to = to.or(Some(clear(from))).unwrap_or_default();
            Some(blend(from, to, p))
        }
    };
    let edge = |look: &SwitchLook, state: bool| {
        f32::from(u8::from(look.border.is_some())) + knob_offset(t, look, state)
    };
    let (from, to) = (edge(&off, false), edge(&on, true));
    SwitchFrame {
        track: blend(off.track, on.track, p),
        border,
        knob: blend(off.knob, on.knob, p),
        knob_x: from + (to - from) * p,
    }
}

/// The knob's left margin inside the track when on or off.
fn knob_offset(t: &Theme, look: &SwitchLook, on: bool) -> f32 {
    let (width, height, knob) = t.spec.switch;
    let knob_width = look.knob_width.unwrap_or(knob);
    let inset = (height - knob) / 2.;
    // The company styles' rings sit inside the track, so the knob keeps the
    // same gap on both sides.
    let edge = if t.style.is_company() && look.border.is_some() {
        1.
    } else {
        0.
    };
    if on {
        width - knob_width - inset - edge
    } else {
        inset - edge
    }
}

/// A slider's track, fill, and knob at `fraction` of the range.
fn slider_track(t: &Theme, fraction: f32) -> Div {
    let white = rgb(0xffffff);
    // A thin track with a fill and a knob, `(width, height)`, that is round
    // unless it is wider than it is tall.
    let thin = |height: f32,
                track: Rgba,
                fill: Rgba,
                (knob_w, knob_h): (f32, f32),
                knob_fill: Rgba,
                ring: Option<(Rgba, f32)>| {
        div()
            .relative()
            .w_full()
            .h(px(height))
            .rounded_full()
            .bg(track)
            .child(div().w(relative(fraction)).h_full().rounded_full().bg(fill))
            .child(
                div()
                    .absolute()
                    .top(px(height / 2. - knob_h / 2.))
                    .left(relative(fraction))
                    .ml(px(-knob_w / 2.))
                    .w(px(knob_w))
                    .h(px(knob_h))
                    .rounded_full()
                    .bg(knob_fill)
                    .when_some(ring, |d, (color, width)| {
                        d.border(px(width)).border_color(color)
                    })
                    .shadow_sm(),
            )
    };
    match t.style {
        // macOS 27: a 6 pt track under a 20x16 capsule knob.
        Style::Mac => thin(6., t.inset, t.accent, (20., 16.), white, None),
        Style::Windows | Style::Gnome => thin(
            4.,
            t.control_hover,
            t.accent,
            (16., 16.),
            white,
            Some((t.border, 1.)),
        ),
        // Kumo's Slider: a recessed, rounded-md track holding a raised
        // range that ends in a grip.
        Style::Cloudflare => div()
            .relative()
            .w_full()
            .h(px(24.))
            .p(px(3.))
            .rounded(px(6.))
            .bg(t.inset)
            .border_1()
            .border_color(t.border)
            .child(
                div()
                    .relative()
                    .h_full()
                    .w(relative(fraction))
                    .min_w(px(14.))
                    .rounded(px(4.))
                    .bg(t.popover)
                    .border_1()
                    .border_color(t.border)
                    .shadow_sm()
                    .child(
                        div()
                            .absolute()
                            .right(px(6.))
                            .top(px(4.))
                            .bottom(px(4.))
                            .w(px(2.))
                            .rounded_full()
                            .bg(Rgba { a: 0.25, ..t.text }),
                    ),
            ),
        // Geist: a gray track and gray-1000 range under a white thumb.
        Style::Vercel => thin(
            4.,
            t.inset,
            t.accent,
            (16., 16.),
            white,
            Some((t.border, 1.)),
        ),
        Style::Linear => thin(4., t.inset, t.accent, (12., 12.), white, None),
        // Lemon UI's seekbar thumb: the accent with a surface-colored ring.
        Style::PostHog => thin(
            4.,
            t.border,
            t.accent,
            (15., 15.),
            t.accent,
            Some((t.surface, 2.)),
        ),
    }
}

fn window_action(area: WindowControlArea, window: &mut Window) {
    match area {
        WindowControlArea::Min => window.minimize_window(),
        WindowControlArea::Max => window.zoom_window(),
        WindowControlArea::Close => window.remove_window(),
        WindowControlArea::Drag => {}
    }
}

/// The flat fill and icon color the Vercel and Cloudflare styles give a
/// video without a poster: Vercel's design.md rejects decorative gradients,
/// and Kumo draws only with its semantic tokens (`kumo-recessed` here).
pub(super) fn flat_placeholder(t: &Theme) -> Option<(Rgba, Rgba)> {
    matches!(t.style, Style::Vercel | Style::Cloudflare).then_some((t.inset, t.muted))
}

/// A placeholder's fill: flat when `flat` is given, or else a gradient with
/// a stable color derived from the title.
fn placeholder_fill(title: &str, flat: Option<(Rgba, Rgba)>) -> gpui::Background {
    if let Some((fill, _)) = flat {
        return fill.into();
    }
    let hash = title
        .bytes()
        .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
    let hue = (hash % 360) as f32 / 360.;
    let shade = ((hash / 360 % 120) as f32 + 180.) % 360. / 360.;
    linear_gradient(
        155.,
        linear_color_stop(hsla(hue, 0.55, 0.42, 1.), 0.),
        linear_color_stop(hsla((hue + shade * 0.3) % 1., 0.5, 0.14, 1.), 1.),
    )
}

/// A placeholder thumbnail: a flat fill when `flat` is given, or else a
/// gradient with a stable color derived from the title.
pub(super) fn thumbnail(
    title: &str,
    width: f32,
    height: f32,
    radius: f32,
    flat: Option<(Rgba, Rgba)>,
) -> Div {
    let icon_color: Hsla = match flat {
        Some((_, color)) => color.into(),
        None => hsla(0., 0., 1., 0.55),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(placeholder_fill(title, flat))
        .child(icon("film", (height * 0.28).clamp(14., 32.), icon_color))
}

/// A frame for a poster image that is still loading: the placeholder's own
/// fill, so the frame never shows black before the image draws. GPUI's
/// `img()` draws nothing for its first 200 ms, then its `with_loading`
/// element; pass the full [`thumbnail`] to `with_loading` and
/// `with_fallback`.
///
/// The fill sits a pixel inside the frame. The image's anti-aliased rounded
/// edge would otherwise let a colored ring of it show around every loaded
/// poster.
pub(super) fn poster_frame(
    title: &str,
    width: f32,
    height: f32,
    radius: f32,
    flat: Option<(Rgba, Rgba)>,
) -> Div {
    div()
        .flex_none()
        .relative()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset(px(1.))
                .rounded(px((radius - 1.).max(0.)))
                .bg(placeholder_fill(title, flat)),
        )
}

impl Flick {
    /// Horizontal space kept free for the native macOS traffic lights, which
    /// fullscreen windows do not show.
    pub(super) fn traffic_light_space(&self) -> f32 {
        if cfg!(target_os = "macos") && !self.fullscreen {
            76.
        } else {
            0.
        }
    }

    /// A video's cached poster, or the placeholder until it exists. A badge
    /// shows the resolution once known.
    pub(super) fn poster(
        &self,
        path: &std::path::Path,
        title: &str,
        width: f32,
        height: f32,
        radius: f32,
        cx: &Context<Self>,
    ) -> Div {
        self.poster_under(path, title, (width, height, radius), None, cx)
    }

    /// A poster whose corner badge gives way to a button drawn over it: the
    /// badge fades out while `yields` says the button shows.
    pub(super) fn poster_under(
        &self,
        path: &std::path::Path,
        title: &str,
        (width, height, radius): (f32, f32, f32),
        yields: Option<BadgeYield>,
        cx: &Context<Self>,
    ) -> Div {
        self.library_ui_state.record_visible_poster(path);
        let video = self.store.data.video(path);
        let t = cx.theme();
        let flat = flat_placeholder(t);
        let Some(poster) = video.and_then(|video| video.poster.clone()) else {
            return thumbnail(title, width, height, radius, flat);
        };
        let placeholder: Rc<str> = title.into();
        let loading = placeholder.clone();
        let badge = video
            .and_then(|video| video.resolution())
            .filter(|_| width >= 120.);
        poster_frame(title, width, height, radius, flat)
            .child(
                img(poster)
                    .when_some(self.library_ui_state.posters.as_ref(), |image, cache| {
                        image.image_cache(cache)
                    })
                    // `with_loading` keeps its timer in element state, which
                    // only an image with an ID has.
                    .id(("poster", gpui::hash(&path)))
                    .absolute()
                    .inset_0()
                    .size_full()
                    // The container's rounding does not clip its image.
                    .rounded(px(radius))
                    .object_fit(ObjectFit::Cover)
                    .with_loading(move || {
                        thumbnail(&loading, width, height, radius, flat).into_any_element()
                    })
                    .with_fallback(move || {
                        thumbnail(&placeholder, width, height, radius, flat).into_any_element()
                    }),
            )
            .when_some(badge, |d, badge| {
                // Raycast's badges are pills in 11 px medium text.
                let mac = t.style == Style::Mac;
                let badge = div()
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .px_1p5()
                    .when(mac, |d| d.rounded_full().font_weight(FontWeight::MEDIUM))
                    .when(!mac, |d| {
                        d.rounded(px(4.)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .bg(rgba(0x000000b3))
                    .text_color(rgb(0xffffff))
                    .text_size(t.font(if mac { 11. } else { 10.5 }))
                    .child(badge);
                d.child(match yields {
                    Some(BadgeYield { hidden: true, .. }) => badge.opacity(0.),
                    Some(BadgeYield { group, .. }) => badge.group_hover(group, |s| s.opacity(0.)),
                    None => badge,
                })
            })
    }

    /// The focus handle that puts the control with this ID in the Tab order.
    pub(super) fn control_handle(&self, id: &ElementId, cx: &App) -> FocusHandle {
        self.control_focus
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    pub(super) fn is_control_handle(&self, handle: &FocusHandle) -> bool {
        self.control_focus.borrow().values().any(|h| h == handle)
    }

    pub(super) fn control_has_focus(&self) -> bool {
        self.focused
            .as_ref()
            .is_some_and(|focused| self.is_control_handle(focused))
    }

    /// Whether the control shows its focus ring and focus tooltip.
    pub(super) fn keyboard_focused(&self, id: &ElementId, cx: &App) -> bool {
        self.keyboard_nav && self.focused.as_ref() == Some(&self.control_handle(id, cx))
    }

    /// Puts a control in the Tab order. GPUI activates focused click targets
    /// with Enter and Space. While navigating by keyboard, the focused control
    /// shows a ring `offset` outside its bounds (negative for hit-area
    /// padding) and its tooltip. Mouse presses keep focus on the window, so
    /// Space keeps controlling playback after clicking a control.
    pub(super) fn focusable(
        &self,
        el: Stateful<Div>,
        id: &ElementId,
        tooltip: Option<SharedString>,
        radius: f32,
        offset: (f32, f32),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        // A control on its way out takes no focus; see `hud_inert`.
        if self.hud_inert.get() {
            return el;
        }
        let t = cx.theme();
        let focused = self.keyboard_focused(id, cx);
        let (x, y) = (offset.0 + RING_GAP, offset.1 + RING_GAP);
        el.track_focus(&self.control_handle(id, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| {
                    this.control_pressed = true;
                    window.prevent_default();
                    this.focus.focus(window);
                }),
            )
            .when(focused, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-y))
                        .bottom(px(-y))
                        .left(px(-x))
                        .right(px(-x))
                        .rounded(px(radius + RING_GAP))
                        .border_2()
                        .border_color(t.focus_ring),
                )
            })
            .when_some(tooltip.filter(|_| focused), |d, tooltip| {
                d.child(
                    div().absolute().left_0().top(relative(1.)).child(
                        deferred(
                            anchored()
                                .snap_to_window_with_margin(px(8.))
                                .child(hint_box(t, tooltip).mt(px(4. - offset.1))),
                        )
                        .with_priority(2),
                    ),
                )
            })
    }

    /// A text button. Primary buttons use the accent color.
    pub(super) fn button(
        &self,
        id: impl Into<ElementId>,
        icon_name: Option<&'static str>,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let look = button_look(t, primary);
        let fg = look.fg;
        let id = id.into();
        let label = label.into();
        let el = button_frame(t, div().id(id.clone()), &look)
            .when(!self.hud_inert.get(), |d| {
                d.cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.control_pressed = true),
                    )
                    .a11y_click(
                        A11y::button(id.clone(), &label).focus(self.control_handle(&id, cx)),
                        cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.overlays.clicked(event);
                            cx.stop_propagation();
                            // What it opens knows whether the keyboard chose it.
                            this.chosen_by = player_ui::Origin::of(event);
                            on_click(this, window, cx);
                            this.chosen_by = player_ui::Origin::Pointer;
                        }),
                    )
            })
            .when_some(icon_name, |d, name| d.child(icon(name, 16., fg)))
            .child(t.case(label));
        self.focusable(el, &id, None, t.radius, (0., 0.), cx)
    }

    /// A dialog's action: a button while the dialog is open, and the same
    /// look with nothing behind it while a closed copy fades out, so the
    /// copy has no tab stop, click, hover, or cursor. GPUI clicks a focused
    /// control on key-up, so a live button there could still act.
    pub(super) fn dialog_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        primary: bool,
        motion: DialogMotion,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        match motion {
            DialogMotion::Closing(_) => inert_button(cx.theme(), id, label, primary),
            DialogMotion::Open(_) => self.button(id, None, label, primary, cx, on_click),
        }
    }

    /// A borderless icon button with a tooltip.
    pub(super) fn icon_button(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.icon_button_with_event(id, name, tooltip, cx, move |this, _, window, cx| {
            on_click(this, window, cx)
        })
    }

    pub(super) fn icon_button_with_event(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        self.tinted_icon_button_with_state(
            id,
            name,
            tooltip,
            t.spec.icon_button,
            t.text,
            t.control_hover,
            None,
            None,
            cx,
            on_click,
        )
    }

    /// An icon button that shows its pressed state, such as a search toggle.
    pub(super) fn icon_toggle(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        on: bool,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        self.tinted_icon_button_with_state(
            id,
            name,
            tooltip,
            t.spec.icon_button,
            t.text,
            t.control_hover,
            on.then(|| pressed(t).into()),
            Some(on),
            cx,
            move |this, _, window, cx| on_click(this, window, cx),
        )
    }

    /// An icon button with a tooltip. Its hit area extends vertically toward
    /// [`MIN_HIT_TARGET`] while the visible button keeps its size. Toolbars
    /// and the player have room above and below their buttons; extending
    /// sideways would overlap neighbors, and GPUI 0.2.2's layout collapses
    /// flex rows whose children have negative horizontal margins.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tinted_icon_button(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        size: f32,
        fg: impl Into<Hsla>,
        hover: impl Into<Hsla>,
        fill: Option<Hsla>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.icon_button_inner(
            id,
            name,
            tooltip.into(),
            true,
            (size, fg.into(), hover.into(), fill),
            None,
            cx,
            move |this, _, window, cx| on_click(this, window, cx),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn tinted_icon_button_with_state(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        tooltip: impl Into<SharedString>,
        size: f32,
        fg: impl Into<Hsla>,
        hover: impl Into<Hsla>,
        fill: Option<Hsla>,
        state: Option<bool>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.icon_button_inner(
            id,
            name,
            tooltip.into(),
            true,
            (size, fg.into(), hover.into(), fill),
            state,
            cx,
            on_click,
        )
    }

    /// [`Flick::tinted_icon_button`] whose tooltip can be left out, as a
    /// button does while its own menu is open below it. Screen readers
    /// still get `label`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn icon_button_tipped(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        label: SharedString,
        show_tip: bool,
        style: (f32, Hsla, Hsla, Option<Hsla>),
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.icon_button_inner(id, name, label, show_tip, style, None, cx, on_click)
    }

    #[allow(clippy::too_many_arguments)]
    fn icon_button_inner(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        label: SharedString,
        show_tip: bool,
        (size, fg, hover, fill): (f32, Hsla, Hsla, Option<Hsla>),
        state: Option<bool>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let tooltip = show_tip.then(|| label.clone());
        let t = cx.theme();
        let id = id.into();
        let radius = match t.style {
            Style::Gnome => 8.,
            // Liquid Glass rounds borderless buttons fully.
            Style::Mac => size / 2.,
            _ => t.radius,
        };
        let pad_y = hit_padding(size);
        let group = SharedString::from(format!("icon-button-{id}"));
        let hint = tooltip.clone();
        let live = !self.hud_inert.get();
        let node = match state {
            Some(on) => A11y::new(id.clone(), A11yRole::Toggle, &label).checked(on),
            None => A11y::button(id.clone(), &label),
        };
        let el = div()
            .id(id.clone())
            .relative()
            .flex_none()
            .w(px(size))
            .h(px(size + pad_y * 2.))
            .my(px(-pad_y))
            .py(px(pad_y))
            .when(live, |d| {
                d.group(group.clone())
                    .cursor_pointer()
                    .when_some(hint, |d, hint| {
                        d.tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.control_pressed = true),
                    )
                    .a11y_click(
                        node.focus(self.control_handle(&id, cx)),
                        cx.listener(move |this, event: &ClickEvent, window, cx| {
                            this.overlays.clicked(event);
                            cx.stop_propagation();
                            on_click(this, event, window, cx);
                        }),
                    )
            })
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(radius))
                    .when_some(fill, |d, fill| d.bg(fill))
                    .when(live, |d| d.group_hover(group, move |s| s.bg(hover)))
                    .child(icon(name, (size * 0.53).round(), fg)),
            );
        self.focusable(el, &id, tooltip, radius, (0., -pad_y), cx)
    }

    /// A macOS 27 toolbar item on a [`glass_group`]: an icon with a tooltip,
    /// or an icon and its label when "Show button labels" is on.
    pub(super) fn glass_item(
        &self,
        id: impl Into<ElementId>,
        name: &'static str,
        label: &'static str,
        show_label: bool,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let id = id.into();
        // Inside the capsule's 1 pt edge.
        let height = GLASS_HEIGHT - 2.;
        let hover = t.control_hover;
        let label = t.case(label);
        let hint = label.clone();
        let el = h_flex()
            .id(id.clone())
            .relative()
            .flex_none()
            .justify_center()
            .gap_1p5()
            .h(px(height))
            .rounded_full()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                A11y::button(id.clone(), &label).focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.overlays.clicked(event);
                    cx.stop_propagation();
                    on_click(this, window, cx);
                }),
            )
            .child(icon(name, 18., t.text))
            .map(|d| {
                if show_label {
                    d.px_3().child(label.clone())
                } else {
                    d.w(px(40.))
                        .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
                }
            });
        self.focusable(
            el,
            &id,
            (!show_label).then_some(label),
            height / 2.,
            (0., 0.),
            cx,
        )
    }

    /// Makes an element behave like a native title bar: drag to move and
    /// double-click to maximize.
    pub(super) fn titlebar_area(&self, el: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        // A title bar on its way out neither moves nor zooms the window.
        if self.hud_inert.get() {
            return el;
        }
        el.when(cfg!(target_os = "windows"), |d| {
            d.window_control_area(WindowControlArea::Drag)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| {
                this.titlebar_pressed = !std::mem::take(&mut this.control_pressed);
                this.should_move = this.titlebar_pressed;
            }),
        )
        .on_mouse_move(cx.listener(|this, _, window, _| {
            if this.should_move {
                this.should_move = false;
                window.start_window_move();
            }
        }))
        // Clicks inside the search field or a button reach here too. A
        // double-click there selects a word or presses twice; it must not
        // zoom or fill the screen.
        .on_click(cx.listener(|this, event: &ClickEvent, window, _| {
            if event.click_count() == 2 && this.titlebar_pressed {
                if cfg!(target_os = "macos") {
                    window.titlebar_double_click();
                } else {
                    window.zoom_window();
                }
            }
        }))
    }

    /// Minimize, maximize, and close, drawn in the selected style when the
    /// platform does not draw them.
    pub(super) fn window_controls(
        &self,
        window: &Window,
        overlay: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !draws_window_controls(window) {
            return None;
        }
        let t = cx.theme();
        let fg = if overlay { rgb(0xffffff) } else { t.text };
        // On their way out (see `hud_inert`) they are only drawn: no
        // window-control areas, which Windows hit-tests on its own.
        let live = !self.hud_inert.get();
        let control = |area: WindowControlArea, id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .when(live, |d| {
                    d.cursor_pointer()
                        .when(cfg!(target_os = "windows"), |d| d.window_control_area(area))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, _| this.control_pressed = true),
                        )
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            window_action(area, window);
                        })
                })
        };
        Some(match t.style {
            Style::Windows => {
                let height = t.titlebar_height;
                let hover = if overlay {
                    rgba(0xffffff1f)
                } else {
                    t.control_hover
                };
                h_flex()
                    .h(px(height))
                    .child(
                        control(WindowControlArea::Min, "window-minimize")
                            .w(px(46.))
                            .h_full()
                            .when(live, |d| d.hover(move |s| s.bg(hover)))
                            .child(icon("minus", 14., fg)),
                    )
                    .child(
                        control(WindowControlArea::Max, "window-maximize")
                            .w(px(46.))
                            .h_full()
                            .when(live, |d| d.hover(move |s| s.bg(hover)))
                            .child(icon("square", 12., fg)),
                    )
                    .child(
                        control(WindowControlArea::Close, "window-close")
                            .w(px(46.))
                            .h_full()
                            .when(live, |d| {
                                d.hover(|s| s.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff)))
                            })
                            .child(icon("x", 14., fg)),
                    )
                    .into_any_element()
            }
            // macOS 27's 14 pt traffic lights, 23 pt apart.
            Style::Mac => {
                let light = |area, id, color: u32| {
                    control(area, id)
                        .size(px(14.))
                        .rounded_full()
                        .bg(rgb(color))
                        .border_1()
                        .border_color(rgba(0x00000033))
                };
                h_flex()
                    .gap(px(9.))
                    .child(light(WindowControlArea::Close, "window-close", 0xff5f57))
                    .child(light(WindowControlArea::Min, "window-minimize", 0xfebc2e))
                    .child(light(WindowControlArea::Max, "window-maximize", 0x28c840))
                    .into_any_element()
            }
            Style::Gnome => {
                let (bg, hover) = if overlay {
                    (rgba(0xffffff26), rgba(0xffffff40))
                } else {
                    (t.control, t.control_hover)
                };
                control(WindowControlArea::Close, "window-close")
                    .size(px(24.))
                    .mx_1()
                    .rounded_full()
                    .bg(bg)
                    .when(live, |d| d.hover(move |s| s.bg(hover)))
                    .child(icon("x", 14., fg))
                    .into_any_element()
            }
            // The company styles are web apps with no window controls of
            // their own; these are their ghost icon buttons.
            Style::Cloudflare | Style::Vercel | Style::Linear | Style::PostHog => {
                let size = t.spec.icon_button;
                let radius = t.radius;
                let hover = if overlay {
                    rgba(0xffffff1f)
                } else {
                    t.control_hover
                };
                let danger = t.danger;
                let ghost = |area, id, name: &'static str, icon_size: f32| {
                    control(area, id)
                        .size(px(size))
                        .rounded(px(radius))
                        .when(live, |d| d.hover(move |s| s.bg(hover)))
                        .child(icon(name, icon_size, fg))
                };
                h_flex()
                    .gap_0p5()
                    .px_2()
                    .child(ghost(
                        WindowControlArea::Min,
                        "window-minimize",
                        "minus",
                        15.,
                    ))
                    .child(ghost(
                        WindowControlArea::Max,
                        "window-maximize",
                        "square",
                        13.,
                    ))
                    .child(
                        ghost(WindowControlArea::Close, "window-close", "x", 15.).when(live, |d| {
                            d.hover(move |s| s.bg(danger).text_color(rgb(0xffffff)))
                        }),
                    )
                    .into_any_element()
            }
        })
    }

    /// The search field, styled for the current platform or design system.
    pub(super) fn search_field(&self, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        // In Settings the field finds settings.
        let settings = self.settings_mode();
        let field_input = if settings {
            &self.settings_search
        } else {
            &self.search_input
        };
        let focused = field_input.read(cx).focused(window);
        let typed = if settings {
            !field_input.read(cx).value().is_empty()
        } else {
            !self.query.is_empty()
        };
        let search_icon = icon("search", 16., t.muted);
        // Shown until the field is used: the command center's shortcut, or
        // in Settings the field's own.
        let hint = (!focused && !typed).then(|| {
            kbd(
                t,
                crate::shortcuts::command(if settings { "f" } else { "k" }),
            )
            .id("search-shortcut")
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if settings {
                    this.focus_search(window, cx);
                } else {
                    this.toggle_palette(window, cx);
                }
            }))
            .flex_none()
        });
        let field = div()
            .id("search-field")
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .min_w(px(0.))
            .px_2p5()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.control_pressed = true;
                    if this.settings_mode() {
                        return;
                    }
                    // Pressing the field shows its results again.
                    let open = this.page != super::Page::Music && !this.query.trim().is_empty();
                    if this.search_menu != open {
                        this.search_menu = open;
                        cx.notify();
                    }
                }),
            )
            // The first Escape, in the field or its menu, closes the results
            // and keeps the text; the field's own Escape clears it after.
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.search_menu {
                    this.search_menu = false;
                    this.search_input.focus_handle(cx).focus(window);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .when(!settings, |d| d.children(self.search_menu(window, cx)));
        let input = div()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .child(field_input.clone());
        let field = field.h(px(t.spec.field));
        match t.style {
            // macOS 27's toolbar search field: a glass capsule.
            Style::Mac => field
                .px_3()
                .rounded_full()
                .bg(glass(t).fill)
                .border_1()
                .border_color(glass(t).edge)
                .when(focused, |d| d.border_2().border_color(t.accent_tint(0.6)))
                .child(search_icon)
                .child(input)
                .children(hint),
            Style::Windows => field
                .rounded(px(4.))
                .bg(t.control)
                .border_1()
                .border_color(t.border)
                .when(focused, |d| d.border_b_2().border_color(t.accent))
                .child(input)
                .children(hint)
                .child(search_icon),
            Style::Gnome => field
                .rounded(px(8.))
                .bg(t.control)
                .when(focused, |d| d.border_2().border_color(t.accent_tint(0.5)))
                .child(search_icon)
                .child(input)
                .children(hint),
            // Kumo's Input: control fill, a line ring that thickens to
            // focus/50 on focus.
            Style::Cloudflare => field
                .px_3()
                .rounded(px(8.))
                .bg(t.control)
                .border_1()
                .border_color(t.border)
                .when(focused, |d| {
                    d.shadow(vec![shadow(
                        Rgba {
                            a: 0.5,
                            ..t.focus_ring
                        },
                        0.,
                        0.,
                        1.5,
                    )])
                })
                .child(search_icon)
                .child(input)
                .children(hint),
            // Geist's Input: a gray-alpha-400 ring, gray-alpha-600 and a
            // 4 px halo on focus.
            Style::Vercel => field
                .rounded(px(6.))
                .bg(t.control)
                .border_1()
                .border_color(t.border)
                .when(focused, |d| {
                    d.border_color(crate::theme::mix(t.border, t.text, 0.3))
                        .shadow(vec![shadow(
                            if t.dark {
                                rgba(0xffffff3d)
                            } else {
                                rgba(0x00000029)
                            },
                            0.,
                            0.,
                            4.,
                        )])
                })
                .child(search_icon)
                .child(input)
                .children(hint),
            Style::Linear => field
                .gap_1p5()
                .px_2()
                .rounded(px(6.))
                .bg(t.control)
                .border_1()
                .border_color(t.border)
                .when(focused, |d| d.border_color(t.accent))
                .child(icon("search", 14., t.muted))
                .child(input)
                .children(hint),
            // LemonInput: input fill, border-primary, border-secondary on
            // focus.
            Style::PostHog => field
                .px_2()
                .rounded(px(6.))
                .bg(t.control)
                .border_1()
                .border_color(t.border)
                .when(focused, |d| {
                    d.border_color(crate::theme::mix(t.border, t.text, 0.3))
                })
                .child(search_icon)
                .child(input)
                .children(hint),
        }
    }

    /// A text field's frame: an editable value, or a selectable read-only
    /// one such as a magnet link or a path.
    pub(super) fn text_field(&self, input: &Entity<TextInput>, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (height, fill) = field_look(t);
        div()
            .flex()
            .items_center()
            .min_w(px(0.))
            .h(px(height))
            .px(px(if t.style.is_company() { 10. } else { 8. }))
            .rounded(px(t.radius))
            .bg(fill)
            .border_1()
            .border_color(t.border)
            .text_size(t.font(t.text_size - 1.))
            .child(input.clone())
    }

    /// A segmented control: a macOS segmented control, a Windows selector
    /// bar, GNOME linked toggle buttons, Kumo's segmented tabs, Geist's
    /// Switch, Linear's view switcher, or Lemon UI's segmented button.
    pub(super) fn segmented<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        cx: &Context<Self>,
        on_select: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let t = cx.theme();
        let on_select = Rc::new(on_select);
        let count = options.len();
        let mut row = segmented_frame(t, h_flex().flex_wrap());
        for (index, (value, label)) in options.iter().copied().enumerate() {
            let on = value == selected;
            let on_select = on_select.clone();
            let item_id = ElementId::from((id, index));
            let item = div()
                .id(item_id.clone())
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .whitespace_nowrap()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.control_pressed = true),
                )
                .a11y_click(
                    A11y::new(item_id.clone(), A11yRole::Tab, label)
                        .selected(on)
                        .focus(self.control_handle(&item_id, cx)),
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        on_select(this, value, window, cx);
                    }),
                );
            let item = self.focusable(item, &item_id, None, segment_radius(t), (0., 0.), cx);
            // macOS divides two unselected segments with a short line.
            if t.style == Style::Mac && index > 0 && !on && options[index - 1].0 != selected {
                row = row.child(
                    div()
                        .flex_none()
                        .w(px(1.))
                        .h(px(12.))
                        .bg(Rgba { a: 0.22, ..t.text }),
                );
            }
            row = row.child(segmented_item(t, item, on, true, index, count).child(t.case(label)));
        }
        row
    }

    /// An on/off switch in the selected style. Clicking it slides the knob
    /// across; drawing it for the first time (opening Settings) or toggling
    /// it from the keyboard doesn't.
    pub(super) fn switch(
        &self,
        id: impl Into<ElementId>,
        label: &str,
        on: bool,
        cx: &Context<Self>,
        on_toggle: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let look = switch_look(t, on);
        let (width, height, knob) = t.spec.switch;
        let radius = look.radius.unwrap_or(height / 2.);
        let id = id.into();
        // Only a click that just happened animates, so the knob never
        // replays when the switch is drawn again later.
        let slide = self
            .switch_slide
            .as_ref()
            .filter(|_| !t.reduce_motion)
            .and_then(|slide| Some((slide.generation, slide.progress(&id, on)?)));
        let (frame, generation) = match slide {
            Some((generation, p)) => (switch_frame(t, p), Some(generation)),
            None => (
                SwitchFrame {
                    track: look.track,
                    border: look.border,
                    knob: look.knob,
                    knob_x: f32::from(u8::from(look.border.is_some())) + knob_offset(t, &look, on),
                },
                None,
            ),
        };
        let ring = f32::from(u8::from(frame.border.is_some()));
        let knob_el = div()
            .ml(px(frame.knob_x - ring))
            .w(px(look.knob_width.unwrap_or(knob)))
            .h(px(knob))
            .rounded(px(look.knob_radius.unwrap_or(knob / 2.)))
            .bg(frame.knob)
            .when(look.knob_shadow, |d| d.shadow_sm());
        let knob_el = match generation {
            // The frame above is drawn from the slide's own fade, so a click
            // mid-slide turns back from where the knob is. This animation
            // only asks for the frames; it ends with the fade.
            Some(generation) => {
                use gpui::{Animation, AnimationExt};
                knob_el
                    .with_animation(
                        ("switch-knob", generation),
                        Animation::new(crate::motion::SWITCH_SLIDE)
                            .with_easing(crate::motion::ease_out()),
                        |knob, _| knob,
                    )
                    .into_any_element()
            }
            None => knob_el.into_any_element(),
        };
        let toggled = id.clone();
        let el = div()
            .id(id.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .w(px(width))
            .h(px(height))
            .rounded(px(radius))
            .bg(frame.track)
            .when_some(frame.border, |d, color| d.border_1().border_color(color))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Toggle, label)
                    .checked(on)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    // Keyboard toggles and reduced motion snap, even mid-slide.
                    let instant = event.is_keyboard() || cx.theme().reduce_motion;
                    this.switch_slide = SwitchSlide::after_toggle(
                        this.switch_slide.take(),
                        toggled.clone(),
                        !on,
                        instant,
                        Instant::now(),
                    );
                    on_toggle(this, window, cx);
                }),
            )
            .child(knob_el);
        self.focusable(el, &id, None, radius, (0., 0.), cx)
    }

    /// A horizontal slider stepping through `range` by `step`. Click or drag
    /// the track, or use the arrow, Home, and End keys while it is focused.
    /// `on_change` runs only when the stepped value changes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn slider(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        value: f32,
        (min, max): (f32, f32),
        step: f32,
        width: f32,
        cx: &Context<Self>,
        on_change: impl Fn(&mut Self, f32, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let bounds = self
            .slider_bounds
            .borrow_mut()
            .entry(id)
            .or_default()
            .clone();
        let measured = bounds.clone();
        let snap = move |v: f32| ((v.clamp(min, max) - min) / step).round() * step + min;
        let fraction = ((value - min) / (max - min)).clamp(0., 1.);
        let at = move |x: Pixels| {
            let b = bounds.get();
            let width = f32::from(b.size.width).max(1.);
            snap(min + (f32::from(x - b.origin.x) / width).clamp(0., 1.) * (max - min))
        };
        // Report only stepped changes, so dragging saves settings sparingly.
        let on_change: Rc<ValueAction> = Rc::new(move |this, next, window, cx| {
            if (next - value).abs() > step / 4. {
                on_change(this, next, window, cx);
            }
        });
        let (down, moved, keyed) = (on_change.clone(), on_change.clone(), on_change.clone());
        let label = label.into();
        let entity = cx.weak_entity();
        let at_move = at.clone();
        let element_id = ElementId::from(id);
        let el = div()
            .id(element_id.clone())
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                canvas(move |b, _, _| measured.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(slider_track(t, fraction))
            .a11y(
                A11y::new(element_id.clone(), A11yRole::Slider, &label)
                    .focus(self.control_handle(&element_id, cx))
                    .number(f64::from(value), (f64::from(min), f64::from(max)), None)
                    .adjust(move |request, window, cx| {
                        let next = match *request {
                            A11yRequest::Increment => value + step,
                            A11yRequest::Decrement => value - step,
                            A11yRequest::Number(value) => value as f32,
                            _ => return,
                        };
                        let _ =
                            entity.update(cx, |this, cx| on_change(this, snap(next), window, cx));
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                    this.dragging_slider = Some(id);
                    down(this, at(e.position.x), window, cx);
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, e: &gpui::MouseMoveEvent, window, cx| {
                    if this.dragging_slider == Some(id) {
                        moved(this, at_move(e.position.x), window, cx);
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let next = match e.keystroke.key.as_str() {
                    "left" | "down" => value - step,
                    "right" | "up" => value + step,
                    "home" => min,
                    "end" => max,
                    _ => return,
                };
                cx.stop_propagation();
                this.keyboard_nav = true;
                keyed(this, snap(next), window, cx);
            }));
        self.focusable(el, &element_id, Some(label), 12., (2., -2.), cx)
    }

    /// Wraps the window in a shadow and resize border when Linux uses
    /// client-side decorations.
    pub(super) fn window_frame(
        &self,
        content: AnyElement,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let Decorations::Client { tiling } = window.window_decorations() else {
            window.set_client_inset(px(0.));
            return div().size_full().child(content).into_any_element();
        };
        window.set_client_inset(px(WINDOW_SHADOW));
        // Over video on a Wayland sub-surface beneath the window (see
        // `wayland_video`), the frame paints nothing inside: its shadow
        // would tint the picture, and the video's square corners would
        // show outside rounded ones.
        let video_beneath =
            self.view == View::Player && self.pip.is_none() && self.native_picture_shown();
        let radius = px(if video_beneath { 0. } else { t.window_radius });
        let border = t.border;
        div()
            .id("window-frame")
            .size_full()
            .bg(transparent_black())
            .when(!tiling.top, |d| d.pt(px(WINDOW_SHADOW)))
            .when(!tiling.bottom, |d| d.pb(px(WINDOW_SHADOW)))
            .when(!tiling.left, |d| d.pl(px(WINDOW_SHADOW)))
            .when(!tiling.right, |d| d.pr(px(WINDOW_SHADOW)))
            .child(
                canvas(
                    |_, window, _| {
                        window.insert_hitbox(
                            Bounds::new(
                                point(px(0.), px(0.)),
                                window.window_bounds().get_bounds().size,
                            ),
                            HitboxBehavior::Normal,
                        )
                    },
                    move |_, hitbox, window, _| {
                        let size = window.window_bounds().get_bounds().size;
                        if let Some(edge) = resize_edge(window.mouse_position(), size, tiling) {
                            window.set_cursor_style(
                                match edge {
                                    ResizeEdge::Top | ResizeEdge::Bottom => {
                                        CursorStyle::ResizeUpDown
                                    }
                                    ResizeEdge::Left | ResizeEdge::Right => {
                                        CursorStyle::ResizeLeftRight
                                    }
                                    ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                                        CursorStyle::ResizeUpLeftDownRight
                                    }
                                    ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                                        CursorStyle::ResizeUpRightDownLeft
                                    }
                                },
                                &hitbox,
                            );
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_move(|_, window, _| window.refresh())
            .on_mouse_down(MouseButton::Left, move |event, window, _| {
                let size = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge(event.position, size, tiling) {
                    window.start_window_resize(edge);
                }
            })
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .cursor(CursorStyle::Arrow)
                    .when(!(tiling.top || tiling.left), |d| d.rounded_tl(radius))
                    .when(!(tiling.top || tiling.right), |d| d.rounded_tr(radius))
                    .when(!(tiling.bottom || tiling.left), |d| d.rounded_bl(radius))
                    .when(!(tiling.bottom || tiling.right), |d| d.rounded_br(radius))
                    .when(!tiling.is_tiled(), |d| d.border_1().border_color(border))
                    .when(!tiling.is_tiled() && !video_beneath, |d| d.shadow_lg())
                    .on_mouse_move(|_, _, cx| cx.stop_propagation())
                    .child(content),
            )
            .into_any_element()
    }
}

/// A modal dialog: a dimmed backdrop that takes every click and scroll,
/// and a panel with a title, body, and right-aligned actions.
///
/// The dimmer and panel fade together where they rest, at the opacity
/// `motion` carries: dialogs stay centered. With [`DialogMotion::Closing`],
/// it is a closed dialog fading out. It only draws: no cover, handlers, or
/// focus, so clicks, scrolls, and keys reach the window beneath. Its caller
/// draws the actions with [`Flick::dialog_button`] and the body without hit
/// areas.
pub(super) fn dialog(
    t: &Theme,
    id: &'static str,
    title: impl Into<SharedString>,
    body: Vec<AnyElement>,
    actions: Div,
    motion: DialogMotion,
) -> AnyElement {
    let title = t.case(title);
    let a11y_title = title.clone();
    // Kumo dims with its recessed color and places dialogs near the top;
    // the others center them over black.
    let backdrop = match t.style {
        Style::Cloudflare => Rgba { a: 0.8, ..t.inset },
        Style::Vercel | Style::Linear | Style::PostHog => rgba(0x00000066),
        _ => rgba(0x00000080),
    };
    let panel = v_flex()
        .w(t.font(480.))
        .max_w_full()
        .rounded(px(t.card_radius))
        .border_1()
        .border_color(t.border)
        .bg(t.popover)
        .shadow_lg()
        .text_color(t.text);
    let panel = match t.style {
        // Geist's Modal: a 12 px material with a background-200 footer.
        Style::Vercel => panel
            .overflow_hidden()
            .rounded(px(12.))
            .bg(t.surface)
            .child(
                v_flex()
                    .p_6()
                    .gap_4()
                    .child(
                        div()
                            .text_size(t.font(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .children(body),
            )
            .child(
                actions
                    .px_6()
                    .py_4()
                    .bg(t.window)
                    .border_t_1()
                    .border_color(t.border),
            ),
        // LemonModal: header and footer divided by border-primary.
        Style::PostHog => panel
            .overflow_hidden()
            .rounded(px(10.))
            .bg(t.surface)
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .border_b_1()
                    .border_color(t.border)
                    .text_size(t.font(18.))
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(v_flex().p_4().gap_3().children(body))
            .child(actions.px_4().py_3().border_t_1().border_color(t.border)),
        Style::Cloudflare => panel
            .w(t.font(512.))
            .rounded(px(12.))
            .bg(t.surface)
            .p_6()
            .gap_4()
            .child(
                div()
                    .text_size(t.font(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(body)
            .child(actions),
        Style::Linear => panel
            .rounded(px(12.))
            .p_5()
            .gap_3()
            .child(
                div()
                    .text_size(t.font(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .children(body)
            .child(actions.mt_1()),
        // macOS 27 alerts share the window's corner radius. The edge and
        // shadow are Raycast's panel's.
        Style::Mac => panel
            .rounded(px(t.window_radius))
            .border_color(t.panel_edge())
            .shadow(panel_shadow())
            .p_5()
            .gap_4()
            .child(
                div()
                    .text_size(t.font(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(body)
            .child(actions),
        _ => panel
            .p_5()
            .gap_4()
            .child(
                div()
                    .text_size(t.font(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .children(body)
            .child(actions),
    };
    let overlay = div()
        .id(id)
        .absolute()
        .inset_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .when(t.style == Style::Cloudflare, |d| d.items_start().pt_16())
        .bg(backdrop);
    let (overlay, opacity) = match motion {
        DialogMotion::Closing(opacity) => (overlay, opacity),
        DialogMotion::Open(opacity) => (
            overlay
                .occlude()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
            opacity,
        ),
    };
    let panel = if matches!(motion, DialogMotion::Open(_)) {
        A11y::new(id, A11yRole::Dialog, &a11y_title).scope(panel)
    } else {
        panel.into_any_element()
    };
    let overlay = overlay
        .child(panel)
        .when(opacity < 1., |d| d.opacity(opacity));
    // Deferred above menus, tooltips, and the command center, which are
    // deferred too, so nothing can be clicked over a dialog.
    deferred(overlay).with_priority(5).into_any_element()
}

/// A grouped list: a macOS inset group, Windows settings cards, a GNOME
/// boxed list, Kumo's layer card, a Geist card, or a bordered Linear or
/// Lemon UI container.
pub(super) fn group(t: &Theme, rows: Vec<AnyElement>) -> Div {
    let mut list = v_flex().w_full();
    let card = |list: Div, radius: f32| {
        list.rounded(px(radius))
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
    };
    list = match t.style {
        // macOS 27's grouped forms are a borderless 12 pt fill.
        Style::Mac => list
            .rounded(px(t.card_radius))
            .bg(t.surface)
            .overflow_hidden(),
        Style::Windows => list.gap_1(),
        Style::Gnome => card(list, 12.).shadow_xs(),
        Style::Cloudflare => card(list, 8.).shadow_xs(),
        Style::Vercel => card(list, 6.),
        Style::Linear => card(list, 8.),
        Style::PostHog => card(list, 6.),
    };
    let divider = match t.style {
        Style::Cloudflare | Style::Vercel | Style::Linear => t.hairline,
        _ => t.border,
    };
    for (index, row) in rows.into_iter().enumerate() {
        let cell = div().w_full();
        list = list.child(match t.style {
            Style::Windows => cell
                .rounded(px(6.))
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .child(row),
            // Dividers start and end at the rows' text, as in macOS forms.
            Style::Mac => cell
                .when(index > 0, |d| {
                    d.child(div().mx(px(t.spec.row.0)).h(px(1.)).bg(divider))
                })
                .child(row),
            _ => cell
                .when(index > 0, |d| d.border_t_1().border_color(divider))
                .child(row),
        });
    }
    list
}

/// Where a row was laid out.
pub(super) type RowBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

thread_local! {
    /// While a page is built, the title of the row to bring into view and
    /// where to record its bounds.
    static REVEAL: RefCell<Option<(SharedString, RowBounds)>> = const { RefCell::new(None) };
}

/// Builds a page with the row titled `title`, if any, recording where it
/// is laid out in `at`.
pub(super) fn revealing_row<T>(
    target: Option<(SharedString, RowBounds)>,
    build: impl FnOnce() -> T,
) -> T {
    REVEAL.set(target);
    let built = build();
    REVEAL.set(None);
    built
}

/// A marker that records where the row, heading, or fold titled `title`
/// is laid out, if it is the one being revealed. The first one laid out
/// wins when two share a title.
pub(super) fn reveal_marker(title: &str) -> Option<AnyElement> {
    let at = REVEAL.with_borrow(|reveal| {
        reveal
            .as_ref()
            .filter(|(target, _)| target.as_ref() == title)
            .map(|(_, at)| at.clone())
    })?;
    Some(
        canvas(
            move |rect, _, _| {
                if at.get().is_none() {
                    at.set(Some(rect));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element(),
    )
}

/// A row in a grouped list. Windows settings cards also show an icon.
pub(super) fn row(
    t: &Theme,
    icon_name: Option<&'static str>,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    trailing: impl IntoElement,
) -> Div {
    let (x, y, min_height) = t.spec.row;
    let (title_weight, detail_size) = match t.style {
        Style::Mac | Style::Windows | Style::Gnome => (None, t.text_size - 1.5),
        Style::Cloudflare => (Some(FontWeight::MEDIUM), 13.),
        Style::Vercel => (Some(FontWeight::MEDIUM), 14.),
        Style::Linear => (Some(FontWeight::MEDIUM), 12.),
        Style::PostHog => (Some(FontWeight::SEMIBOLD), 13.),
    };
    let title = title.into();
    h_flex()
        .w_full()
        .gap_3()
        .px(px(x))
        .py(px(y))
        .min_h(px(min_height))
        .when_some(reveal_marker(&title), |d, marker| {
            d.relative().child(marker)
        })
        .when_some(
            icon_name.filter(|_| t.style == Style::Windows),
            |d, name| d.child(icon(name, 20., t.text)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(px(100.))
                .a11y(
                    A11y::new(title.clone(), A11yRole::Text, &title)
                        .help(detail.as_ref().map_or("", AsRef::<str>::as_ref)),
                )
                .gap_0p5()
                .child(
                    div()
                        .when_some(title_weight, |d, weight| d.font_weight(weight))
                        .child(title),
                )
                .when_some(detail, |d, detail| {
                    d.child(
                        div()
                            .text_size(t.font(detail_size))
                            .text_color(t.muted)
                            .child(detail),
                    )
                }),
        )
        .child(trailing)
}

/// A group heading above a grouped list or grid.
pub(super) fn section_title(t: &Theme, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    let heading = div()
        .relative()
        .mb_2()
        .a11y(A11y::new(text.clone(), A11yRole::Heading, &text))
        .children(reveal_marker(&text));
    match t.style {
        // Raycast's section headers: 11 px in the secondary color, at the
        // medium weight its small labels use.
        Style::Mac => heading
            .px_1()
            .text_size(t.font(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.muted),
        Style::Windows => heading
            .text_size(t.font(14.))
            .font_weight(FontWeight::SEMIBOLD),
        Style::Gnome => heading.text_size(t.font(15.)).font_weight(FontWeight::BOLD),
        // Kumo's heading3: text-lg, semibold.
        Style::Cloudflare => heading
            .mb_3()
            .text_size(t.font(16.))
            .font_weight(FontWeight::SEMIBOLD),
        // Geist's heading-20.
        Style::Vercel => heading
            .mb_3()
            .text_size(t.font(20.))
            .font_weight(FontWeight::SEMIBOLD),
        Style::Linear => heading
            .text_size(t.font(14.))
            .font_weight(FontWeight::SEMIBOLD),
        Style::PostHog => heading.text_size(t.font(16.)).font_weight(FontWeight::BOLD),
    }
    .child(t.case(text))
}

/// A turning arc for waits that take a while. Shown only while something
/// loads: it re-renders its view every frame. Still under reduced motion.
/// `id` must differ between spinners that can be on screen together.
pub(super) fn spinner(
    t: &Theme,
    id: impl Into<ElementId>,
    size: f32,
    color: impl Into<gpui::Hsla>,
) -> AnyElement {
    use gpui::{Animation, AnimationExt, Transformation, percentage};
    let arrow = icon("loader", size, color);
    if t.reduce_motion {
        return arrow.into_any_element();
    }
    arrow
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900)).repeat(),
            |arrow, delta| arrow.with_transformation(Transformation::rotate(percentage(delta))),
        )
        .into_any_element()
}

/// An inline message: an InfoBar on Windows, Kumo's Banner, Geist's Note,
/// Lemon UI's LemonBanner, or a banner elsewhere.
#[track_caller]
pub(super) fn notice(t: &Theme, error: bool, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    notice_frame(
        t,
        error,
        notice_text(t)
            .a11y(A11y::new("notice", A11yRole::Text, &text))
            .child(text),
    )
}

/// A notice whose words scroll past `max_height`, so a long message (many
/// files that couldn't be added) never pushes what follows, or the
/// notice's own buttons, out of reach.
pub(super) fn capped_notice(
    t: &Theme,
    error: bool,
    id: &'static str,
    scroll: &gpui::ScrollHandle,
    text: impl Into<SharedString>,
    max_height: Pixels,
) -> Div {
    let text = text.into();
    notice_frame(
        t,
        error,
        notice_text(t)
            .id(id)
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(scroll)
            .a11y(A11y::new(id, A11yRole::Text, &text))
            .child(text),
    )
}

fn notice_text(t: &Theme) -> Div {
    div()
        .flex_1()
        .min_w(px(0.))
        .text_size(t.font(t.text_size - 1.))
}

fn notice_frame(t: &Theme, error: bool, text: impl IntoElement) -> Div {
    let tone = if error { t.danger } else { t.accent };
    let tint = |alpha: f32| Rgba { a: alpha, ..tone };
    let (tint, border, radius, icon_color) = match t.style {
        Style::Mac => (tint(if error { 0.14 } else { 0.12 }), t.border, 12., tone),
        Style::Windows => (tint(if error { 0.14 } else { 0.12 }), t.border, 6., tone),
        Style::Gnome => (tint(if error { 0.14 } else { 0.12 }), t.border, 12., tone),
        // Kumo's info banner is blue-tinted and borderless.
        Style::Cloudflare => (tint(0.1), tint(0.), 8., tone),
        // Geist's Note: a tinted fill with a stronger border of the same hue;
        // the default note is gray.
        Style::Vercel if error => (tint(0.08), tint(0.35), 6., tone),
        Style::Vercel => (t.surface, t.border, 6., t.text),
        Style::Linear => (t.surface, t.border, 8., if error { tone } else { t.muted }),
        // LemonBanner: an info banner is a plain bordered fill.
        Style::PostHog if error => (tint(0.1), tint(0.5), 6., tone),
        Style::PostHog => (t.surface, t.border, 6., t.muted),
    };
    let (x, y) = match t.style {
        Style::Cloudflare => (16., 12.),
        Style::PostHog => (12., 10.),
        _ => (12., 8.),
    };
    h_flex()
        .w_full()
        .gap_3()
        .px(px(x))
        .py(px(y))
        .rounded(px(radius))
        .bg(tint)
        .border_1()
        .border_color(border)
        .when(t.style == Style::PostHog, |d| {
            d.font_weight(FontWeight::MEDIUM)
        })
        .child(icon(
            if error { "circle-alert" } else { "info" },
            16.,
            icon_color,
        ))
        .child(text)
}

/// A text field's height and fill. macOS 27's fields are 24 pt, on the text
/// background. In dark mode Raycast's are white 5% over what they sit on,
/// which High contrast swaps for an opaque fill below every page background,
/// so placeholders keep the contrast they were raised to.
fn field_look(t: &Theme) -> (f32, Rgba) {
    match t.style {
        Style::Mac => (
            24.,
            match (t.dark, t.high_contrast) {
                (true, false) => rgba(0xffffff0d),
                (true, true) => rgb(0x181818),
                (false, _) => rgb(0xffffff),
            },
        ),
        style if style.is_company() => (t.spec.field, t.control),
        _ => (28., t.control),
    }
}

/// The keys of a shortcut's text, in order: `⌘K` gives ⌘ and K, and
/// `Ctrl+Shift+K` gives Ctrl, Shift, and K.
fn shortcut_keys(text: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = text;
    'keys: while !rest.is_empty() {
        for symbol in ["⌘", "⌥", "⇧", "⌃"] {
            if let Some(after) = rest.strip_prefix(symbol).filter(|after| !after.is_empty()) {
                keys.push(symbol.to_owned());
                rest = after;
                continue 'keys;
            }
        }
        for name in ["Ctrl", "Alt", "Super", "Shift"] {
            if let Some(after) = rest
                .strip_prefix(name)
                .and_then(|after| after.strip_prefix('+'))
                .filter(|after| !after.is_empty())
            {
                keys.push(name.to_owned());
                rest = after;
                continue 'keys;
            }
        }
        keys.push(rest.to_owned());
        break;
    }
    keys
}

/// A keyboard shortcut hint, such as ⌘K.
pub(super) fn kbd(t: &Theme, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    // Raycast's KeyboardKey: one 20 px box per key, 6 px corners, an inset
    // ring at 20% of the text color, and 11 px medium text in the
    // secondary color.
    if t.style == Style::Mac {
        let edge = t.panel_edge();
        return h_flex()
            .gap(px(2.))
            .children(shortcut_keys(&text).into_iter().map(|key| {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(20.))
                    .min_w(px(20.))
                    .px_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(edge)
                    .text_size(t.font(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.muted)
                    .child(key)
            }));
    }
    let base = div()
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.font(11.))
        .text_color(t.muted);
    match t.style {
        Style::Mac | Style::Windows | Style::Gnome => base
            .px_1()
            .rounded(px(4.))
            .border_1()
            .border_color(t.border),
        Style::Cloudflare => base
            .px_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(t.border)
            .bg(t.surface),
        // Geist's KeyboardInput: Geist Mono on background-100.
        Style::Vercel => base
            .h(px(20.))
            .px_1()
            .rounded(px(4.))
            .border_1()
            .border_color(t.border)
            .bg(t.surface)
            .font_family(t.mono.clone())
            .text_size(t.font(12.)),
        Style::Linear => base.h(px(18.)).px_1().rounded(px(4.)).bg(t.inset),
        Style::PostHog => base
            .px_1()
            .rounded(px(4.))
            .border_1()
            .border_color(t.border)
            .border_b_2()
            .bg(t.surface),
    }
    .child(text)
}

/// A menu or popover panel in the selected style.
pub(super) fn popover(t: &Theme) -> Div {
    let panel = v_flex()
        .bg(t.popover)
        .border_1()
        .border_color(t.border)
        .rounded(px(t.spec.menu_radius))
        .text_color(t.text);
    match t.style {
        // Kumo's dropdown: rounded-lg, shadow-lg, a line ring, 6 px inset.
        Style::Cloudflare => panel.p_1p5().shadow_lg(),
        // Geist's material-menu: 12 px corners, 8 px inset.
        Style::Vercel => panel.p_2().shadow_lg(),
        Style::Linear => panel
            .p_1()
            .when(t.dark, |d| d.border_color(rgba(0xffffff14)))
            .shadow_lg(),
        Style::PostHog => panel.p_1().shadow_md(),
        // Raycast's panels: 12 px corners, a 20% ring, its layered shadow,
        // and rows 4 px in.
        Style::Mac => panel
            .p_1()
            .border_color(t.panel_edge())
            .shadow(panel_shadow()),
        _ => panel.p_1().shadow_lg(),
    }
}

/// One row of a [`popover`] menu: padding, corners, and hover.
pub(super) fn menu_item(t: &Theme, item: Stateful<Div>) -> Stateful<Div> {
    let hover = t.selection;
    let item = item.hover(move |s| s.bg(hover)).cursor_pointer();
    match t.style {
        Style::Cloudflare => item.gap_2().px_2().py_1p5().rounded(px(6.)),
        Style::Vercel => item.gap_2().px_2().h(px(40.)).rounded(px(6.)),
        Style::Linear => item
            .gap_2()
            .px_2()
            .h(px(30.))
            .rounded(px(5.))
            .text_size(t.font(13.)),
        Style::PostHog => item.gap_1p5().px_1p5().h(px(30.)).rounded(px(6.)),
        // Raycast's 32 px action rows, rounded to sit concentric in the
        // panel's corners.
        Style::Mac => item
            .gap_2()
            .min_h(px(32.))
            .px_2()
            .py_1()
            .rounded(px(t.spec.menu_radius - 4.)),
        _ => item.gap_2().px_2().py_1p5().rounded(px(t.radius)),
    }
}

/// Vertical hit-area padding that brings an icon button of `size` to
/// [`MIN_HIT_TARGET`].
fn hit_padding(size: f32) -> f32 {
    ((MIN_HIT_TARGET - size) / 2.).max(0.)
}

fn resize_edge(
    position: gpui::Point<Pixels>,
    size: gpui::Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let shadow = px(WINDOW_SHADOW);
    let corner = px(WINDOW_SHADOW * 1.5);
    let left = position.x < shadow && !tiling.left;
    let right = position.x > size.width - shadow && !tiling.right;
    let top = position.y < shadow && !tiling.top;
    let bottom = position.y > size.height - shadow && !tiling.bottom;
    let near_left = position.x < corner;
    let near_right = position.x > size.width - corner;
    let near_top = position.y < corner;
    let near_bottom = position.y > size.height - corner;
    Some(match () {
        _ if (top && near_left) || (left && near_top) => ResizeEdge::TopLeft,
        _ if (top && near_right) || (right && near_top) => ResizeEdge::TopRight,
        _ if (bottom && near_left) || (left && near_bottom) => ResizeEdge::BottomLeft,
        _ if (bottom && near_right) || (right && near_bottom) => ResizeEdge::BottomRight,
        _ if top => ResizeEdge::Top,
        _ if bottom => ResizeEdge::Bottom,
        _ if left => ResizeEdge::Left,
        _ if right => ResizeEdge::Right,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{SwitchSlide, button_look, field_look, shortcut_keys, switch_frame, switch_look};
    use crate::theme::{
        Fonts, HIGH_TEXT_CONTRAST, Style, TEXT_CONTRAST, Theme, accents, composite, contrast_ratio,
    };
    use std::time::{Duration, Instant};

    const STYLES: [Style; 7] = [
        Style::Mac,
        Style::Windows,
        Style::Gnome,
        Style::Cloudflare,
        Style::Vercel,
        Style::Linear,
        Style::PostHog,
    ];

    /// Shortcut hints split into one box per key, as Raycast draws them.
    #[test]
    fn shortcut_hints_split_into_keys() {
        for (text, keys) in [
            ("⌘K", vec!["⌘", "K"]),
            ("⌘⇧F", vec!["⌘", "⇧", "F"]),
            ("Ctrl+K", vec!["Ctrl", "K"]),
            ("Ctrl+Shift+L", vec!["Ctrl", "Shift", "L"]),
            ("Ctrl++", vec!["Ctrl", "+"]),
            ("⌘", vec!["⌘"]),
            ("Space", vec!["Space"]),
            ("Page Up", vec!["Page Up"]),
        ] {
            assert_eq!(shortcut_keys(text), keys, "{text}");
        }
    }

    /// Every style, scheme, accent, and contrast setting.
    fn themes() -> Vec<(String, Theme, f32)> {
        let fonts = Fonts::for_tests();
        let accents = std::iter::once(None).chain(accents().into_iter().map(|(_, c)| Some(c)));
        let mut themes = Vec::new();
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
                        themes.push((case, t, target));
                    }
                }
            }
        }
        themes
    }

    /// A pressed button's label keeps the theme's text contrast on its
    /// pressed fill, over every page background, in every style.
    #[test]
    fn pressed_buttons_keep_their_label_contrast() {
        let mut failures = Vec::new();
        for (case, t, target) in themes() {
            for primary in [true, false] {
                let look = button_look(&t, primary);
                // Styles that only push the face (Lemon UI) keep the resting
                // colors, which the theme's own palette test covers.
                let Some(pressed) = look.press.bg else {
                    continue;
                };
                let label = look.press.fg.unwrap_or(look.fg);
                let worst = t
                    .backgrounds()
                    .iter()
                    .map(|bg| contrast_ratio(label, composite(pressed, *bg)))
                    .fold(f32::INFINITY, f32::min);
                if worst < target {
                    failures.push(format!("{case}: pressed primary={primary} {worst:.2}"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// An empty field's placeholder keeps the theme's text contrast on the
    /// field's fill, over every page background, in the macOS style.
    #[test]
    fn mac_field_placeholders_keep_their_contrast() {
        let mut failures = Vec::new();
        for (case, t, target) in themes() {
            if t.style != Style::Mac {
                continue;
            }
            let (_, fill) = field_look(&t);
            let worst = t
                .backgrounds()
                .iter()
                .map(|bg| contrast_ratio(t.muted, composite(fill, *bg)))
                .fold(f32::INFINITY, f32::min);
            if worst < target {
                failures.push(format!("{case}: {worst:.2}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn a_switch_track_follows_the_knob_from_off_to_on() {
        let fonts = Fonts::for_tests();
        for style in STYLES {
            for dark in [false, true] {
                let t = Theme::new(style, dark, None, &fonts);
                let (off, on) = (switch_look(&t, false), switch_look(&t, true));
                let (start, end) = (switch_frame(&t, 0.), switch_frame(&t, 1.));
                assert_eq!(
                    (start.track, start.knob),
                    (off.track, off.knob),
                    "{style:?}"
                );
                assert_eq!((end.track, end.knob), (on.track, on.knob), "{style:?}");
                // A ring only one state has fades instead of switching.
                if let (Some(_), None) = (off.border, on.border) {
                    assert_eq!(end.border.map(|b| b.a), Some(0.), "{style:?}");
                }
                let mut previous = start.knob_x;
                for step in 1..=10 {
                    let x = switch_frame(&t, step as f32 / 10.).knob_x;
                    assert!(x >= previous, "{style:?} knob moved back at {step}");
                    previous = x;
                }
            }
        }
        // Windows' off track is transparent: halfway shows the accent at
        // half strength, not a darker mix with black.
        let t = Theme::new(Style::Windows, false, None, &fonts);
        let half = switch_frame(&t, 0.5).track;
        assert!((half.a - 0.5).abs() < 1e-4);
        assert!((half.r - t.accent.r).abs() < 1e-4 && (half.b - t.accent.b).abs() < 1e-4);
    }

    #[test]
    fn a_switch_reversed_mid_slide_turns_back_from_where_it_is() {
        let fonts = Fonts::for_tests();
        let t = Theme::new(Style::Windows, false, None, &fonts);
        let id: gpui::ElementId = "autoplay".into();
        let t0 = Instant::now();
        let on = SwitchSlide::toggled(None, id.clone(), true, t0);
        let mid = t0 + Duration::from_millis(15);
        let before = on.knob.value_at(mid);
        let off = SwitchSlide::toggled(Some(on), id.clone(), false, mid);
        let after = off.knob.value_at(mid);
        assert_eq!(off.knob.target(), 0.);
        assert!(before > 0. && before < 1., "{before}");
        // At the moment it turns: the same place, and the same track.
        assert!((after - before).abs() < 1e-4, "{before} -> {after}");
        let (a, b) = (switch_frame(&t, before), switch_frame(&t, after));
        assert!((a.track.a - b.track.a).abs() < 0.05);
        assert!((a.knob_x - b.knob_x).abs() < 1.);
        // Drawn for the state it is heading to, and not for the old one.
        assert!(off.progress(&id, false).is_some() || !off.knob.running());
        assert_eq!(off.progress(&id, true), None);
        assert_eq!(off.progress(&"labels".into(), false), None);
    }

    #[test]
    fn a_keyboard_toggle_mid_slide_snaps() {
        let id: gpui::ElementId = "autoplay".into();
        let t0 = Instant::now();
        let sliding = SwitchSlide::after_toggle(None, id.clone(), true, false, t0);
        assert!(
            sliding
                .as_ref()
                .is_some_and(|slide| slide.knob.running_at(t0))
        );
        // Space on the focused switch while the knob is still moving.
        let mid = t0 + Duration::from_millis(30);
        assert!(SwitchSlide::after_toggle(sliding, id.clone(), false, true, mid).is_none());
        // A click after that slides again, from the side it snapped to.
        let again = SwitchSlide::after_toggle(None, id, true, false, mid).unwrap();
        assert_eq!(again.knob.target(), 1.);
    }

    #[test]
    fn a_clicked_switch_slides_toward_its_new_state() {
        let t0 = Instant::now();
        let on = SwitchSlide::toggled(None, "autoplay".into(), true, t0);
        assert_eq!(on.generation, 0);
        assert_eq!(on.knob.target(), 1.);
        // Clicking again heads back from wherever the knob is.
        let off = SwitchSlide::toggled(Some(on), "autoplay".into(), false, t0);
        assert_eq!(off.generation, 1);
        assert_eq!(off.knob.target(), 0.);
        // Another switch starts from its own side.
        let other = SwitchSlide::toggled(Some(off), "labels".into(), true, t0);
        assert_eq!(other.generation, 2);
        assert_eq!(other.knob.target(), 1.);
        assert!(other.knob.running_at(t0));
        // And it has stopped once the slide's time is up.
        assert!(!other.knob.running_at(t0 + crate::motion::SWITCH_SLIDE));
    }
}
