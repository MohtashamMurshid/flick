//! Messages: Flick's and libmpv's log lines inside Flick, as VLC's Tools ›
//! Messages, filtered by how serious they are and where they came from.
//! The page reads the ends of `flick.log` and `mpv.log` (see `logs`) once
//! a second while it is open.

use super::*;
use crate::i18n::tr;
use std::io::{Read, Seek, SeekFrom};

/// How much of each log's end is read.
const TAIL_BYTES: u64 = 256 * 1024;
/// How many lines the page lists, newest last.
const SHOWN_LINES: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
    Info,
    Debug,
}

impl Level {
    pub const ALL: [Self; 4] = [Self::Error, Self::Warning, Self::Info, Self::Debug];

    fn label(self) -> &'static str {
        match self {
            Self::Error => tr("Errors"),
            Self::Warning => tr("Warnings"),
            Self::Info => tr("Info"),
            Self::Debug => tr("Debug"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Flick,
    Mpv,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub origin: Origin,
    pub level: Level,
    pub text: String,
}

/// The Messages page's state.
pub struct Messages {
    lines: Vec<Line>,
    read_at: Option<Instant>,
    /// The least serious level shown.
    pub level: Level,
    /// Which logs are shown; None is both.
    pub origin: Option<Origin>,
}

impl Default for Messages {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            read_at: None,
            level: Level::Info,
            origin: None,
        }
    }
}

/// A `tracing` line's level: `2026-11-30T… INFO flick::ui: …`.
fn flick_level(line: &str) -> Level {
    let word = line.split_whitespace().nth(1).unwrap_or_default();
    match word {
        "ERROR" => Level::Error,
        "WARN" => Level::Warning,
        "INFO" => Level::Info,
        _ => Level::Debug,
    }
}

/// A libmpv log line's level: `[   0.068][w][cplayer] …`.
fn mpv_level(line: &str) -> Level {
    match line
        .split(']')
        .nth(1)
        .and_then(|part| part.strip_prefix('['))
    {
        Some("f" | "e") => Level::Error,
        Some("w") => Level::Warning,
        Some("i") => Level::Info,
        _ => Level::Debug,
    }
}

/// The last whole lines of `path`, up to [`TAIL_BYTES`].
fn tail(path: &std::path::Path) -> Vec<String> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let length = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let start = length.saturating_sub(TAIL_BYTES);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if start > 0 && !lines.is_empty() {
        // The first line was cut in the middle.
        lines.remove(0);
    }
    lines
}

/// Reads both logs: Flick's, then libmpv's, each in order.
pub fn read() -> Vec<Line> {
    let Some(folder) = crate::logs::folder() else {
        return Vec::new();
    };
    let flick = tail(&folder.join("flick.log"))
        .into_iter()
        .map(|text| Line {
            origin: Origin::Flick,
            level: flick_level(&text),
            text,
        });
    let mpv = tail(&folder.join("mpv.log")).into_iter().map(|text| Line {
        origin: Origin::Mpv,
        level: mpv_level(&text),
        text,
    });
    flick.chain(mpv).collect()
}

impl Flick {
    /// Rereads the logs while the Messages page shows; true when it did.
    pub(super) fn follow_messages(&mut self) -> bool {
        if self.view != View::Library || self.page != Page::Messages {
            return false;
        }
        if self
            .messages
            .read_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return false;
        }
        self.messages.lines = read();
        self.messages.read_at = Some(Instant::now());
        true
    }

    fn shown_messages(&self) -> Vec<&Line> {
        let shown: Vec<&Line> = self
            .messages
            .lines
            .iter()
            .filter(|line| line.level <= self.messages.level)
            .filter(|line| {
                self.messages
                    .origin
                    .is_none_or(|origin| origin == line.origin)
            })
            .collect();
        let skip = shown.len().saturating_sub(SHOWN_LINES);
        shown.into_iter().skip(skip).collect()
    }

    pub(super) fn messages_page(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let mut levels = h_flex().gap_1().flex_wrap();
        for level in Level::ALL {
            levels = levels.child(self.button(
                ("message-level", level as usize),
                None,
                level.label(),
                self.messages.level == level,
                cx,
                move |this, _, cx| {
                    this.messages.level = level;
                    cx.notify();
                },
            ));
        }
        let mut origins = h_flex().gap_1();
        for (index, (label, origin)) in [
            (tr("Both"), None),
            ("Flick", Some(Origin::Flick)),
            ("libmpv", Some(Origin::Mpv)),
        ]
        .into_iter()
        .enumerate()
        {
            origins = origins.child(self.button(
                ("message-origin", index),
                None,
                label,
                self.messages.origin == origin,
                cx,
                move |this, _, cx| {
                    this.messages.origin = origin;
                    cx.notify();
                },
            ));
        }
        let shown = self.shown_messages();
        let text: String = shown
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let actions = h_flex()
            .gap_2()
            .child(self.button(
                "messages-copy",
                Some("copy"),
                tr("Copy"),
                false,
                cx,
                move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                },
            ))
            .child(self.button(
                "messages-folder",
                Some("folder-open"),
                tr("Show in Folder"),
                false,
                cx,
                |this, _, cx| this.show_log(cx),
            ));
        let mut list = v_flex()
            .id("messages-list")
            .flex_1()
            .min_h(px(200.))
            .overflow_y_scroll()
            .p_2()
            .rounded(px(t.radius))
            .bg(t.control)
            .font_family(t.mono.clone())
            .text_size(t.font(11.));
        if shown.is_empty() {
            list = list.child(
                div()
                    .text_color(t.muted)
                    .child(tr("No messages at this level yet.")),
            );
        }
        for (index, line) in shown.iter().enumerate() {
            let color = match line.level {
                Level::Error => t.danger,
                Level::Warning => t.accent_text,
                Level::Info => t.text,
                Level::Debug => t.muted,
            };
            list = list.child(
                div()
                    .id(("message", index))
                    .text_color(color)
                    .child(line.text.clone()),
            );
        }
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .justify_between()
                    .child(h_flex().gap_4().flex_wrap().child(levels).child(origins))
                    .child(actions),
            )
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_read_from_both_logs() {
        assert_eq!(
            flick_level("2026-11-30T03:11:09.325Z  WARN flick::playback: GPU off"),
            Level::Warning
        );
        assert_eq!(
            flick_level("2026-11-30T03:11:09Z ERROR flick: x"),
            Level::Error
        );
        assert_eq!(
            flick_level("2026-11-30T03:11:09Z DEBUG flick: x"),
            Level::Debug
        );
        assert_eq!(
            mpv_level("[   0.068][w][cplayer] Something"),
            Level::Warning
        );
        assert_eq!(mpv_level("[  24.131][e][lavf] ...fatal"), Level::Error);
        assert_eq!(mpv_level("[   0.068][v][cplayer] verbose"), Level::Debug);
        assert_eq!(mpv_level("[   0.068][i][cplayer] info"), Level::Info);
        assert_eq!(mpv_level("garbage"), Level::Debug);
    }

    #[test]
    fn tails_drop_a_cut_first_line() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("big.log");
        let line = "x".repeat(99) + "\n";
        std::fs::write(&path, line.repeat(4000)).unwrap();
        let lines = tail(&path);
        assert!(lines.len() < 4000);
        assert!(lines.iter().all(|line| line.len() == 99));
        assert!(tail(&folder.path().join("missing.log")).is_empty());
    }
}
