use gpui::{AssetSource, Hsla, SharedString, Styled, Svg, px, svg};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU8, Ordering};

macro_rules! embedded_icons {
    ($($name:literal),* $(,)?) => {
        /// Every icon name, in the default set.
        #[cfg(test)]
        const NAMES: &[&str] = &[$($name),*];
        const ICONS: &[(&str, &[u8])] = &[$(
            (concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg"))),
            (concat!("icons/phosphor/", $name, ".svg"), include_bytes!(concat!("../assets/icons/phosphor/", $name, ".svg"))),
            (concat!("icons/lucide/", $name, ".svg"), include_bytes!(concat!("../assets/icons/lucide/", $name, ".svg"))),
        )*];
    };
}

embedded_icons!(
    "folder-open",
    "loader",
    "film",
    "history",
    "keyboard",
    "volume-2",
    "volume-x",
    "minus",
    "plus",
    "maximize",
    "minimize",
    "rotate-ccw",
    "rotate-cw",
    "play",
    "pause",
    "check",
    "x",
    "captions",
    "audio-lines",
    "circle-alert",
    "upload",
    "search",
    "library",
    "arrow-left",
    "download",
    "share-2",
    "folder-plus",
    "house",
    "palette",
    "square",
    "copy",
    "monitor",
    "info",
    "sun",
    "eye-off",
    "magnet",
    "picture-in-picture",
    "sliders",
    "camera",
    "repeat",
    "seek-back",
    "seek-forward",
    "list",
    "chevron-up",
    "chevron-down",
    "more-horizontal",
);

macro_rules! posthog_icons {
    ($($name:literal),* $(,)?) => {
        /// PostHog's sets have no magnet, speaker, repeat, chevron-up,
        /// exit-fullscreen, or picture-in-picture icon; those fall back to
        /// the default set.
        const POSTHOG_ICONS: &[(&str, &[u8])] = &[$(
            (concat!("icons/posthog/", $name, ".svg"), include_bytes!(concat!("../assets/icons/posthog/", $name, ".svg"))),
        )*];
    };
}

posthog_icons!(
    "arrow-left",
    "audio-lines",
    "camera",
    "captions",
    "check",
    "chevron-down",
    "circle-alert",
    "copy",
    "download",
    "eye-off",
    "film",
    "folder-open",
    "folder-plus",
    "history",
    "house",
    "info",
    "keyboard",
    "library",
    "list",
    "maximize",
    "minus",
    "monitor",
    "more-horizontal",
    "palette",
    "pause",
    "play",
    "plus",
    "rotate-ccw",
    "rotate-cw",
    "search",
    "seek-back",
    "seek-forward",
    "share-2",
    "sliders",
    "square",
    "sun",
    "upload",
    "x",
);

/// The icon family an interface style draws with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum IconSet {
    /// Hugeicons, for the platform styles.
    Default,
    /// Phosphor, which Cloudflare's Kumo uses.
    Phosphor,
    /// Lucide, the closest openly licensed match for Geist's and Linear's
    /// own icons, which are not published under a license.
    Lucide,
    /// PostHog's own icons.
    PostHog,
}

impl IconSet {
    fn dir(self) -> &'static str {
        match self {
            Self::Default => "",
            Self::Phosphor => "phosphor/",
            Self::Lucide => "lucide/",
            Self::PostHog => "posthog/",
        }
    }
}

static ICON_SET: AtomicU8 = AtomicU8::new(IconSet::Default as u8);

/// Chooses the icon family for every icon drawn after this.
pub fn set_icon_set(set: IconSet) {
    ICON_SET.store(set as u8, Ordering::Relaxed);
}

fn icon_set() -> IconSet {
    match ICON_SET.load(Ordering::Relaxed) {
        1 => IconSet::Phosphor,
        2 => IconSet::Lucide,
        3 => IconSet::PostHog,
        _ => IconSet::Default,
    }
}

fn find(path: &str) -> Option<&'static [u8]> {
    ICONS
        .iter()
        .chain(POSTHOG_ICONS)
        .find(|(name, _)| *name == path)
        .map(|(_, bytes)| *bytes)
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        // An icon a set lacks comes from the default set.
        let fallback = || {
            let name = path.rsplit('/').next()?;
            find(&format!("icons/{name}"))
        };
        Ok(find(path).or_else(fallback).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .chain(POSTHOG_ICONS)
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect())
    }
}

pub fn icon(name: &'static str, size: f32, color: impl Into<Hsla>) -> Svg {
    let icon = svg()
        .path(format!("icons/{}{name}.svg", icon_set().dir()))
        .size(px(size))
        .text_color(color);
    // A mirrored layout points "back" to the right, as the reading order
    // runs. Media controls keep their direction.
    if name == "arrow-left" && gpui::mirrored_layout() {
        icon.with_transformation(gpui::Transformation::scale(gpui::size(-1., 1.)))
    } else {
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads_in_every_set() {
        for set in [
            IconSet::Default,
            IconSet::Phosphor,
            IconSet::Lucide,
            IconSet::PostHog,
        ] {
            for name in NAMES {
                let path = format!("icons/{}{name}.svg", set.dir());
                let bytes = Assets.load(&path).unwrap();
                assert!(bytes.is_some_and(|b| b.starts_with(b"<svg")), "{path}");
            }
        }
    }
}
