//! The command center. ⌘K or Ctrl+K opens one large search field over any
//! view. It finds library videos, searches online, downloads a pasted
//! YouTube, X, web, or magnet link, and runs commands. Arrow keys choose,
//! Enter runs the choice, and Escape or a click outside closes it.

use super::{
    library_ui::{is_torrent_link, result_detail},
    *,
};
use crate::i18n::{tr, trf};
use crate::remote_client::Sheet;
use gpui::{AnyElement, FontWeight, ScrollHandle, deferred};

/// Library videos listed for typed text, before the online and command rows.
const LIBRARY_MATCHES: usize = 6;
/// Videos listed under Continue Watching before anything is typed.
const RECENT_VIDEOS: usize = 4;

pub(super) struct Palette {
    selected: usize,
    /// The text last searched online from here. Its results are listed while
    /// the field still holds it.
    online: Option<String>,
    scroll: ScrollHandle,
    /// Bring the selection into view on the next render, after arrow keys.
    reveal: Cell<bool>,
    /// When the searching spinner shows, for the search request it is
    /// keyed to.
    spinner: RefCell<SearchSpinner>,
}

/// The searching spinner for one search request. It shows after
/// [`crate::motion::LOADING_DELAY`], so a fast answer never flashes it, and
/// once shown stays at least [`crate::motion::LOADING_MIN`], beside the
/// results if they arrive sooner, so it never flashes for a frame either.
/// The results themselves are never held back.
#[derive(Debug, Default)]
struct SearchSpinner {
    generation: u64,
    started: Option<Instant>,
    shown: Option<Instant>,
    /// When the timer already scheduled wakes the palette.
    wake: Option<Instant>,
}

impl SearchSpinner {
    /// Follows search `generation` for this frame: whether the spinner
    /// shows, and when that could next change by time alone.
    fn follow(&mut self, generation: u64, busy: bool, now: Instant) -> (bool, Option<Instant>) {
        use crate::motion::{LOADING_DELAY, LOADING_MIN};
        if generation != self.generation {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        if busy {
            let started = *self.started.get_or_insert(now);
            if self.shown.is_none() && now.saturating_duration_since(started) >= LOADING_DELAY {
                self.shown = Some(now);
            }
        } else {
            self.started = None;
            if self
                .shown
                .is_some_and(|shown| now.saturating_duration_since(shown) >= LOADING_MIN)
            {
                self.shown = None;
            }
        }
        let next = match (self.started, self.shown) {
            (Some(started), None) => Some(started + LOADING_DELAY),
            (None, Some(shown)) => Some(shown + LOADING_MIN),
            _ => None,
        };
        (self.shown.is_some(), next)
    }

    /// Whether a wake at `at` still has to be scheduled. Notes it as
    /// scheduled, so each wait sets one timer.
    fn schedule(&mut self, at: Instant) -> bool {
        let new = self.wake != Some(at);
        self.wake = Some(at);
        new
    }

    /// The timer for `at` fired. A timer can fire a little early, so the
    /// frame it wakes may find the wait not quite over and schedule again.
    fn woke(&mut self, at: Instant) {
        if self.wake == Some(at) {
            self.wake = None;
        }
    }
}

#[derive(Clone)]
enum Action {
    Play(PathBuf),
    /// Play the typed web link without downloading it.
    Stream,
    Player,
    Link,
    /// The typed link, on this paired server.
    LinkTo(String),
    /// Paste a link to download on this paired server.
    DownloadTo(String),
    SearchOnline,
    Result(usize),
    Page(Page),
    Control(Control),
    /// Choose a disc, its folder, or an image to play.
    OpenDisc,
    Dvd(crate::dvd_nav::Command),
    Bluray(crate::bluray_nav::Command),
    /// Play what this AVFoundation device captures.
    #[cfg(target_os = "macos")]
    Capture(crate::capture_mac::Device),
    #[cfg(target_os = "macos")]
    StopCapture,
    Quit,
}

/// The online section's one state. Each renders differently, and only one
/// shows at a time. The search menu under the search field shares it.
#[derive(Debug)]
pub(super) enum Online<'a> {
    /// Not searched for this text yet: offer to.
    Offer,
    /// Running. Results that have arrived are listed above the spinner.
    Searching(&'a [flick_torrent::catalog::SearchResult]),
    /// Finished with results.
    Found(&'a [flick_torrent::catalog::SearchResult]),
    /// Finished, and nothing was found.
    NoResults,
    /// Failed, or every source that answered was unavailable: say why and
    /// offer to try again.
    Failed(String),
}

/// The online section for the typed text, from the search's state. Results
/// for an older search are never shown: `searched` is false unless the last
/// search was for exactly this text.
pub(super) fn online_state<'a>(
    searched: bool,
    searching: bool,
    results: Option<&'a flick_torrent::catalog::SearchResults>,
    error: Option<&str>,
) -> Online<'a> {
    if !searched {
        return Online::Offer;
    }
    let items = results.map_or(&[][..], |results| results.items.as_slice());
    if searching {
        return Online::Searching(items);
    }
    if !items.is_empty() {
        return Online::Found(items);
    }
    if let Some(error) = error {
        return Online::Failed(error.to_owned());
    }
    match results {
        Some(results) if !results.unavailable.is_empty() => Online::Failed(trf(
            "Unavailable sources: {0}.",
            &[&results.unavailable.join(", ")],
        )),
        Some(_) => Online::NoResults,
        // Cancelled before anything came back.
        None => Online::Offer,
    }
}

struct Item {
    section: &'static str,
    icon: &'static str,
    title: SharedString,
    detail: Option<SharedString>,
    /// A keyboard shortcut for the same thing, shown on the right.
    keys: Option<SharedString>,
    /// What Enter does, shown in the footer.
    verb: &'static str,
    action: Action,
}

#[cfg(target_os = "macos")]
fn capture_items() -> impl Iterator<Item = Item> {
    super::media_open::capture_devices_cached()
        .into_iter()
        .map(|device| Item {
            section: tr("Commands"),
            icon: "camera",
            title: trf("Capture from {0}", &[&device.label]).into(),
            detail: device.detail.clone().map(Into::into),
            keys: None,
            verb: tr("Play"),
            action: Action::Capture(device),
        })
}

impl Flick {
    /// Opens the command center, or closes it if it is open.
    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        self.menu = None;
        self.close_menus();
        self.search_menu = false;
        self.palette = Some(Palette {
            selected: 0,
            online: None,
            scroll: ScrollHandle::new(),
            reveal: Cell::new(false),
            spinner: RefCell::default(),
        });
        self.palette_input
            .update(cx, |input, cx| input.set_value("", cx));
        self.palette_input.focus_handle(cx).focus(window);
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus.focus(window);
            cx.notify();
        }
    }

    /// The field changed: start again at the first row.
    pub(super) fn palette_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(palette) = &mut self.palette {
            palette.selected = 0;
            palette.reveal.set(true);
        }
        cx.notify();
    }

    /// Runs the selected row, as Enter does: whatever it opens, it opens
    /// from the keyboard.
    pub(super) fn palette_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.palette.as_ref().map(|palette| palette.selected) {
            self.run_palette(index, palette_choice(None), window, cx);
        }
    }

    fn palette_query(&self, cx: &App) -> String {
        self.palette_input.read(cx).value().trim().to_owned()
    }

    /// The online section for typed words, or None where there is none: a
    /// link to download, or fewer than three characters.
    fn palette_online(&self, query: &str) -> Option<Online<'_>> {
        #[cfg(target_os = "macos")]
        if query == tr("Capture from") {
            return None;
        }
        if query.chars().count() < 3
            || is_torrent_link(query)
            || flick_fetch::web_link(query).is_some()
        {
            return None;
        }
        let searched = self.palette.as_ref().and_then(|p| p.online.as_deref()) == Some(query);
        Some(online_state(
            searched,
            self.searching,
            self.search_results.as_ref(),
            self.search_error.as_deref(),
        ))
    }

    fn palette_items(&self, cx: &App) -> Vec<Item> {
        let query = self.palette_query(cx);
        #[cfg(target_os = "macos")]
        if query == tr("Capture from") {
            return capture_items().collect();
        }
        let mut items = Vec::new();
        // A link is something to download, not words to look for.
        if is_torrent_link(&query) {
            items.push(Item {
                section: tr("Download"),
                icon: "magnet",
                title: tr("Download this torrent").into(),
                detail: Some(tr("Magnet link · See its files before downloading").into()),
                keys: None,
                verb: tr("Download"),
                action: Action::Link,
            });
            items.extend(self.download_to_items(Sheet::Torrent));
            return items;
        }
        if let Some(url) = crate::streams::network_stream(&query) {
            items.push(Item {
                section: tr("Play"),
                icon: "play",
                title: tr("Play network stream").into(),
                detail: Some(crate::streams::title(url).into()),
                keys: None,
                verb: tr("Play"),
                action: Action::Stream,
            });
            return items;
        }
        if let Some(link) = flick_fetch::web_link(&query) {
            let page = matches!(link, Ok(flick_fetch::WebLink::Page(_)));
            if let Ok(link) = &link {
                items.push(Item {
                    section: tr("Play"),
                    icon: "play",
                    title: tr("Play without downloading").into(),
                    detail: Some(trf("Stream from {0}", &[&link.site()]).into()),
                    keys: None,
                    verb: tr("Play"),
                    action: Action::Stream,
                });
            }
            let (title, detail) = match link {
                Ok(link @ flick_fetch::WebLink::Archive(_)) => (
                    trf("Download from {0}", &[&link.site()]),
                    tr("Choose files first").to_owned(),
                ),
                Ok(link) => (trf("Download video from {0}", &[&link.site()]), query),
                Err(error) => (
                    tr("This link can't be downloaded").to_owned(),
                    format!("{error:#}"),
                ),
            };
            items.push(Item {
                section: tr("Download"),
                icon: "download",
                title: title.into(),
                detail: Some(detail.into()),
                keys: None,
                verb: tr("Download"),
                action: Action::Link,
            });
            if page {
                items.extend(self.download_to_items(Sheet::Link));
            }
            return items;
        }
        // A time such as 12:34 goes there in the playing video.
        if self.view == View::Player
            && self.file_loaded
            && let Some(seconds) = crate::model::parse_time(&query)
        {
            items.push(Item {
                section: tr("Player"),
                icon: "history",
                title: trf("Go to {0}", &[&format_time(seconds)]).into(),
                detail: (self.snapshot.duration > 0.)
                    .then(|| format!("of {}", format_time(self.snapshot.duration)).into()),
                keys: None,
                verb: tr("Go"),
                action: Action::Control(Control::SeekTo(seconds)),
            });
        }
        let words = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let matches = |text: &str| {
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let (section, videos) = if query.is_empty() {
            (
                tr("Continue Watching"),
                self.store
                    .data
                    .continue_watching()
                    .take(RECENT_VIDEOS)
                    .map(|file| (file.path.clone(), file.title.clone()))
                    .collect::<Vec<_>>(),
            )
        } else {
            (
                tr("Library"),
                self.store
                    .data
                    .library
                    .iter()
                    .rev()
                    .filter(|video| {
                        let title = self.store.data.normalized_title(&video.path).unwrap_or("");
                        words.iter().all(|word| title.contains(word))
                    })
                    .take(LIBRARY_MATCHES)
                    .map(|video| (video.path.clone(), video.title.clone()))
                    .collect(),
            )
        };
        for (path, title) in videos {
            let (_, detail) = self.video_detail(&path);
            items.push(Item {
                section,
                icon: "play",
                title: title.into(),
                detail: Some(detail.into()),
                keys: None,
                verb: tr("Play"),
                action: Action::Play(path),
            });
        }
        #[cfg(target_os = "macos")]
        items.extend(capture_items().filter(|item| {
            matches(&item.title) || item.detail.as_ref().is_some_and(|detail| matches(detail))
        }));
        #[cfg(target_os = "macos")]
        if self.is_capturing() && matches(tr("Stop Capture")) {
            items.push(Item {
                section: tr("Commands"),
                icon: "x",
                title: tr("Stop Capture").into(),
                detail: None,
                keys: None,
                verb: tr("Stop"),
                action: Action::StopCapture,
            });
        }
        match self.palette_online(&query) {
            Some(Online::Searching(results) | Online::Found(results)) => {
                for (index, result) in results.iter().enumerate() {
                    items.push(Item {
                        section: tr("Online"),
                        icon: if result.archive_id.is_some() {
                            "download"
                        } else {
                            "magnet"
                        },
                        title: result.name.clone().into(),
                        detail: Some(result_detail(result).into()),
                        keys: None,
                        verb: tr("Download"),
                        action: Action::Result(index),
                    });
                }
            }
            Some(Online::Offer) => items.push(Item {
                section: tr("Online"),
                icon: "search",
                title: trf("Search online for “{0}”", &[&query]).into(),
                detail: Some(tr("Find videos to download").into()),
                keys: None,
                verb: tr("Search"),
                action: Action::SearchOnline,
            }),
            Some(Online::Failed(error)) => items.push(Item {
                section: tr("Online"),
                icon: "search",
                title: tr("Try again").into(),
                detail: Some(error.into()),
                keys: None,
                verb: tr("Retry"),
                action: Action::SearchOnline,
            }),
            // Shown as a line under the section, not as a row to choose.
            Some(Online::NoResults) | None => {}
        }
        items.extend(
            self.palette_commands()
                .into_iter()
                .filter(|item| matches(&item.title)),
        );
        items
    }

    /// "Download to Mac mini" for each paired server that takes this kind
    /// of download now.
    fn download_to_items(&self, sheet: Sheet) -> Vec<Item> {
        self.remote
            .destinations(&self.store.data)
            .into_iter()
            .filter(|destination| destination.selectable(sheet))
            .filter_map(|destination| {
                Some(Item {
                    section: tr("Download"),
                    icon: "download",
                    title: trf("Download to {0}", &[&destination.name]).into(),
                    detail: Some(destination.detail(sheet).into())
                        .filter(|d: &SharedString| !d.is_empty()),
                    keys: None,
                    verb: tr("Download"),
                    action: Action::LinkTo(destination.id?),
                })
            })
            .collect()
    }

    fn palette_commands(&self) -> Vec<Item> {
        let command = |icon, title: &'static str, keys: Option<String>, action| Item {
            section: tr("Commands"),
            icon,
            title: title.into(),
            detail: None,
            keys: keys.map(Into::into),
            verb: tr("Run"),
            action,
        };
        let key = |key: &str| Some(crate::shortcuts::command(key));
        let shortcut = |shortcut: Shortcut| {
            let binding = self.store.data.shortcuts.binding(shortcut);
            (!binding.is_empty()).then(|| crate::shortcuts::display(binding))
        };
        let mut items = Vec::new();
        if self.view == View::Library && self.source().is_some() {
            items.push(command(
                "play",
                tr("Return to Player"),
                None,
                Action::Player,
            ));
        }
        if self.view == View::Player && self.file_loaded {
            items.extend([
                command(
                    "maximize",
                    tr("Toggle Fullscreen"),
                    shortcut(Shortcut::Fullscreen),
                    Action::Control(Control::Fullscreen),
                ),
                command(
                    "picture-in-picture",
                    tr("Picture in Picture"),
                    shortcut(Shortcut::PictureInPicture),
                    Action::Control(Control::Pip),
                ),
                command(
                    "captions",
                    tr("Load Subtitle File…"),
                    key("l"),
                    Action::Control(Control::Subtitle),
                ),
                command(
                    "audio-lines",
                    tr("Load Audio File…"),
                    None,
                    Action::Control(Control::AudioFile),
                ),
                command(
                    "sliders",
                    tr("Video Adjustments"),
                    None,
                    Action::Control(Control::Video),
                ),
                command(
                    "list",
                    tr("Queue and Chapters"),
                    None,
                    Action::Control(Control::Queue),
                ),
                command(
                    "camera",
                    if self.recording.is_some() {
                        tr("Stop Recording")
                    } else {
                        tr("Record the Stream")
                    },
                    shortcut(Shortcut::Record),
                    Action::Control(Control::Record),
                ),
                command(
                    "plus",
                    tr("Add Bookmark"),
                    shortcut(Shortcut::AddBookmark),
                    Action::Control(Control::AddBookmark),
                ),
                command(
                    "list",
                    tr("Bookmarks"),
                    None,
                    Action::Control(Control::Bookmarks),
                ),
                command(
                    "history",
                    tr("Sleep Timer"),
                    None,
                    Action::Control(Control::SleepTimer),
                ),
                command(
                    "download",
                    tr("Convert / Save"),
                    None,
                    Action::Control(Control::Convert),
                ),
                command(
                    "info",
                    tr("Media Information"),
                    shortcut(Shortcut::MediaInfo),
                    Action::Control(Control::Info),
                ),
                command(
                    "audio-lines",
                    tr("Audio Equalizer"),
                    None,
                    Action::Control(Control::Equalizer),
                ),
                command(
                    "play",
                    tr("Playback Speed"),
                    None,
                    Action::Control(Control::Speed),
                ),
                command(
                    "camera",
                    tr("Save a Screenshot"),
                    shortcut(Shortcut::Screenshot),
                    Action::Control(Control::Shortcut(Shortcut::Screenshot)),
                ),
                command(
                    "copy",
                    tr("Copy the Frame"),
                    shortcut(Shortcut::CopyScreenshot),
                    Action::Control(Control::Shortcut(Shortcut::CopyScreenshot)),
                ),
                command(
                    "copy",
                    tr("Copy Text in the Frame"),
                    shortcut(Shortcut::CopyText),
                    Action::Control(Control::Shortcut(Shortcut::CopyText)),
                ),
                command(
                    "repeat",
                    if self.snapshot.loop_file {
                        tr("Stop Repeating")
                    } else {
                        tr("Repeat This Video")
                    },
                    shortcut(Shortcut::LoopFile),
                    Action::Control(Control::Shortcut(Shortcut::LoopFile)),
                ),
            ]);
        }
        items.push(command(
            "folder-open",
            tr("Open Disc or Disc Image…"),
            None,
            Action::OpenDisc,
        ));
        if let Some(dvd) = self.dvd_view() {
            use crate::dvd_nav::Command as Dvd;
            items.extend([
                command(
                    "play",
                    tr("DVD Title Menu"),
                    None,
                    Action::Dvd(Dvd::TitleMenu),
                ),
                command(
                    "play",
                    tr("DVD Root Menu"),
                    None,
                    Action::Dvd(Dvd::RootMenu),
                ),
            ]);
            let titles = dvd.info.titles.len() as i32;
            let chapters = dvd.info.title_info().map_or(0, |title| title.parts);
            for (count, chapter) in [(titles, false), (chapters, true)] {
                for number in 1..=count {
                    let (title, action) = if chapter {
                        (trf("DVD Chapter {0}", &[&number]), Dvd::Chapter(number))
                    } else {
                        (trf("DVD Title {0}", &[&number]), Dvd::Title(number))
                    };
                    items.push(Item {
                        section: tr("Commands"),
                        icon: "play",
                        title: title.into(),
                        detail: None,
                        keys: None,
                        verb: tr("Run"),
                        action: Action::Dvd(action),
                    });
                }
            }
        }
        if let Some(bluray) = self.bluray_view() {
            use crate::bluray_nav::Command as Bluray;
            items.push(command(
                "play",
                tr("Blu-ray Top Menu"),
                None,
                Action::Bluray(Bluray::TopMenu),
            ));
            if bluray.info.popup {
                items.push(command(
                    "play",
                    tr("Blu-ray Pop-up Menu"),
                    None,
                    Action::Bluray(Bluray::Popup),
                ));
            }
            let chapters = if bluray.info.interactive() {
                0
            } else {
                bluray.info.chapters.len() as u32
            };
            for (count, chapter) in [(bluray.info.title_count(), false), (chapters, true)] {
                for number in 1..=count {
                    let (title, action) = if chapter {
                        (
                            trf("Blu-ray Chapter {0}", &[&number]),
                            Bluray::Chapter(number),
                        )
                    } else {
                        (trf("Blu-ray Title {0}", &[&number]), Bluray::Title(number))
                    };
                    items.push(Item {
                        section: tr("Commands"),
                        icon: "play",
                        title: title.into(),
                        detail: None,
                        keys: None,
                        verb: tr("Run"),
                        action: Action::Bluray(action),
                    });
                }
            }
        }
        items.extend([
            command(
                "folder-open",
                tr("Open File…"),
                None,
                Action::Control(Control::Open),
            ),
            command(
                "plus",
                tr("Add Videos to Library…"),
                (self.view == View::Library).then(|| crate::shortcuts::command("o")),
                Action::Control(Control::AddVideos),
            ),
            command(
                "folder-plus",
                tr("Add Folder to Library…"),
                None,
                Action::Control(Control::AddFolder),
            ),
            command(
                "magnet",
                tr("Paste Link to Download"),
                None,
                Action::Control(Control::PasteMagnet),
            ),
            command(
                "share-2",
                tr("Share a File or Folder…"),
                None,
                Action::Control(Control::Share),
            ),
        ]);
        // Paste a link straight to another machine.
        items.extend(
            self.remote
                .destinations(&self.store.data)
                .into_iter()
                .filter(|d| d.selectable(Sheet::Torrent) || d.selectable(Sheet::Link))
                .filter_map(|destination| {
                    Some(Item {
                        section: tr("Commands"),
                        icon: "download",
                        title: trf(tr("Download to {0}…"), &[&destination.name]).into(),
                        detail: Some(tr("Paste a magnet or video link").into()),
                        keys: None,
                        verb: tr("Run"),
                        action: Action::DownloadTo(destination.id?),
                    })
                }),
        );
        items.extend([
            command("house", tr("Go to Home"), None, Action::Page(Page::Home)),
            command(
                "film",
                tr("Go to All Videos"),
                None,
                Action::Page(Page::Videos),
            ),
            command(
                "library",
                tr("Go to Shows"),
                None,
                Action::Page(Page::Shows),
            ),
            command(
                "audio-lines",
                tr("Go to Music"),
                None,
                Action::Page(Page::Music),
            ),
            command(
                "history",
                tr("Go to History"),
                None,
                Action::Page(Page::History),
            ),
            command(
                "download",
                tr("Go to Downloads"),
                None,
                Action::Page(Page::Downloads),
            ),
            command(
                "palette",
                tr("Open Settings"),
                key(","),
                Action::Page(Page::Settings),
            ),
            command(
                "keyboard",
                tr("Keyboard Shortcuts"),
                shortcut(Shortcut::ShowShortcuts),
                Action::Page(Page::Shortcuts),
            ),
            command("list", tr("Messages"), None, Action::Page(Page::Messages)),
            command("x", tr("Quit Flick"), key("q"), Action::Quit),
        ]);
        items
    }

    /// Runs row `index`, chosen as `origin` says.
    fn run_palette(
        &mut self,
        index: usize,
        origin: player_ui::Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.palette_items(cx).into_iter().nth(index) else {
            return;
        };
        let query = self.palette_query(cx);
        if let Action::SearchOnline = item.action {
            // Results are listed here, and under the search field once this closes.
            if let Some(palette) = &mut self.palette {
                palette.online = Some(query.clone());
            }
            self.search_input
                .update(cx, |input, cx| input.set_value(query.clone(), cx));
            self.query = query;
            self.search_menu = true;
            self.search(cx);
            return;
        }
        // Any other choice acts now; results under the search field would
        // only cover where it leads.
        self.search_menu = false;
        self.close_palette(window, cx);
        match item.action {
            Action::Play(path) => self.open(path, origin, window, cx),
            Action::Stream => self.open_stream(query.clone(), origin, window, cx),
            Action::Player => {
                if self.source().is_some() {
                    self.entered_player = Instant::now();
                    self.view = View::Player;
                    self.leave_library_for_player(window, cx);
                }
            }
            Action::Link if is_torrent_link(&query) => {
                self.resolve(flick_torrent::TorrentInput::Magnet(query), cx)
            }
            Action::Link => {
                self.search_link(&query, cx);
            }
            Action::LinkTo(server) => {
                // The sheet opens with this machine chosen.
                let sheet = if is_torrent_link(&query) {
                    Sheet::Torrent
                } else {
                    Sheet::Link
                };
                self.remote.remember_destination(sheet, Some(server));
                if sheet == Sheet::Torrent {
                    self.resolve(flick_torrent::TorrentInput::Magnet(query), cx)
                } else {
                    self.search_link(&query, cx);
                }
            }
            Action::DownloadTo(server) => {
                self.remote
                    .remember_destination(Sheet::Torrent, Some(server.clone()));
                self.remote.remember_destination(Sheet::Link, Some(server));
                self.paste_link(cx);
            }
            Action::Result(index) => {
                if let Some(result) = self
                    .search_results
                    .as_ref()
                    .and_then(|results| results.items.get(index))
                    .cloned()
                {
                    self.download_result(&result, cx);
                }
            }
            Action::Page(page) => self.show_page(page, window, cx),
            Action::Control(control) => self.handle(control, window, cx),
            Action::Quit => cx.defer(crate::shutdown::request),
            Action::OpenDisc => self.choose_disc(window, cx),
            Action::Dvd(command) => self.dvd_command(command, cx),
            Action::Bluray(command) => self.bluray_command(command, cx),
            #[cfg(target_os = "macos")]
            Action::Capture(device) => self.open_capture(device, origin, window, cx),
            #[cfg(target_os = "macos")]
            Action::StopCapture => self.stop_capture(window, cx),
            Action::SearchOnline => {}
        }
        cx.notify();
    }

    fn move_palette_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.palette_items(cx).len();
        if let Some(palette) = &mut self.palette
            && count > 0
        {
            palette.selected =
                (palette.selected as isize + step).rem_euclid(count as isize) as usize;
            palette.reveal.set(true);
            cx.notify();
        }
    }

    pub(super) fn palette_view(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let t = cx.theme().clone();
        let query = self.palette_query(cx);
        let online = self.palette_online(&query);
        // The spinner waits, keyed to this request, so a fast answer never
        // flashes it; the words say "Searching online…" from the start.
        let spinning = {
            let busy = matches!(online, Some(Online::Searching(_)));
            let mut spinner = palette.spinner.borrow_mut();
            let (shown, next) = spinner.follow(self.search_generation, busy, Instant::now());
            // One wake for when it could next change, not a frame each frame.
            if let Some(at) = next
                && spinner.schedule(at)
            {
                let generation = self.search_generation;
                cx.spawn(async move |this, cx| {
                    let wait = at.saturating_duration_since(Instant::now());
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.search_generation == generation
                            && let Some(palette) = &this.palette
                        {
                            palette.spinner.borrow_mut().woke(at);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            shown
        };
        let items = self.palette_items(cx);
        let selected = palette.selected.min(items.len().saturating_sub(1));
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 48.).clamp(320., 680.);
        // A fixed height keeps the centered panel still while results change.
        let list_height = (f32::from(viewport.height) * 0.55).clamp(140., 480.);

        let heading = |text: &'static str| {
            div()
                .px_2()
                .pt_2()
                .pb_1()
                .text_size(t.font(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(text)
        };
        let keycap = |text: SharedString| {
            div()
                .flex_none()
                .px_1p5()
                .rounded(px(4.))
                .border_1()
                .border_color(t.border)
                .text_size(t.font(11.))
                .text_color(t.muted)
                .child(text)
        };

        let mut list = v_flex()
            .id("palette-list")
            .track_scroll(&palette.scroll)
            .overflow_y_scroll()
            .h(px(list_height))
            .px_2()
            .py_1p5();
        // A search running or finished empty is a line in the Online
        // section, between its results and the commands, never a row. The
        // spinner's room is kept on it, so its words never move.
        let slot = || {
            div().flex_none().size(px(14.)).when(spinning, |d| {
                d.child(super::chrome_ui::spinner(
                    &t,
                    ("palette-searching", self.search_generation),
                    14.,
                    t.muted,
                ))
            })
        };
        let online_note = match online {
            Some(Online::Searching(_)) => {
                Some(h_flex().gap_2().child(slot()).child(tr("Searching online…")))
            }
            Some(Online::NoResults) => Some(h_flex().gap_2().child(slot()).child(trf("Nothing found online for “{0}”. Try another title, or paste a YouTube, X, or magnet link.", &[&query]))),
            // The search ended just after the spinner appeared: the results
            // show, and the spinner stays beside them, alone in its room,
            // for the rest of its minimum.
            Some(Online::Found(_) | Online::Failed(_)) if spinning => Some(h_flex().child(slot())),
            _ => None,
        }
        .map(|note| {
            note.px_2()
                .py_2()
                .text_size(t.font(12.))
                .text_color(t.muted)
        });
        let showing_note = online_note.is_some();
        let mut online_note = online_note;
        let commands_at = items
            .iter()
            .position(|item| item.section == tr("Commands"))
            .unwrap_or(items.len());
        let mut child = 0;
        let mut section = None;
        let mut flush_note =
            |list: Stateful<Div>, section: &mut Option<&'static str>, child: &mut usize| {
                let Some(note) = online_note.take() else {
                    return list;
                };
                let mut list = list;
                if *section != Some(tr("Online")) {
                    *section = Some(tr("Online"));
                    list = list.child(heading(tr("Online")));
                    *child += 1;
                }
                *child += 1;
                list.child(note)
            };
        for (index, item) in items.iter().enumerate() {
            if index == commands_at {
                list = flush_note(list, &mut section, &mut child);
            }
            if section != Some(item.section) {
                section = Some(item.section);
                list = list.child(heading(item.section));
                child += 1;
            }
            if index == selected && palette.reveal.take() {
                palette.scroll.scroll_to_item(child);
            }
            let leading = match &item.action {
                Action::Play(path) => self.poster(path, &item.title, 48., 27., 4., cx),
                _ => div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(6.))
                    .bg(t.control)
                    .child(icon(item.icon, 16., t.text)),
            };
            let row = h_flex()
                .id(("palette-item", index))
                .gap_3()
                .px_2()
                .min_h(px(44.))
                .py_1()
                .rounded(px(8.))
                .cursor_pointer()
                .when(index == selected, |d| d.bg(t.selection))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if let Some(palette) = &mut this.palette
                        && palette.selected != index
                    {
                        palette.selected = index;
                        cx.notify();
                    }
                }))
                .a11y_click(
                    A11y::new(("palette-item", index), A11yRole::MenuItem, &item.title)
                        .selected(index == selected),
                    cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.run_palette(index, palette_choice(Some(event)), window, cx)
                    }),
                )
                .child(leading)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(item.title.clone()),
                        )
                        .when_some(item.detail.clone(), |d, detail| {
                            d.child(
                                div()
                                    .text_size(t.font(12.))
                                    .text_color(t.muted)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(detail),
                            )
                        }),
                )
                .children(item.keys.clone().map(keycap));
            list = list.child(row);
            child += 1;
        }
        list = flush_note(list, &mut section, &mut child);
        // One message when nothing at all matches; a running or empty
        // online search already says so itself.
        if items.is_empty() && !showing_note {
            list = list.child(div().px_2().py_4().text_color(t.muted).child(tr(
                "No matches. Paste a YouTube, X, or magnet link to download it.",
            )));
        }

        let field = h_flex()
            .gap_3()
            .px_4()
            .h(px(56.))
            .border_b_1()
            .border_color(t.border)
            .child(icon("search", 20., t.muted))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(self.palette_input.clone()),
            )
            .child(keycap("esc".into()));
        let verb = items.get(selected).map_or("", |item| item.verb);
        let footer = h_flex()
            .gap_3()
            .px_4()
            .h(px(36.))
            .border_t_1()
            .border_color(t.border)
            .text_size(t.font(12.))
            .text_color(t.muted)
            .child(div().flex_1().child("Flick"))
            .child(tr("↑↓ Choose"))
            .when(!verb.is_empty(), |d| {
                d.child(h_flex().gap_1().child(verb).child(keycap("↵".into())))
            });
        let panel = v_flex()
            .id("palette")
            .occlude()
            .w(px(width))
            .bg(t.popover)
            .border_1()
            .border_color(if t.style == Style::Linear && t.dark {
                rgba(0xffffff14)
            } else {
                t.border
            })
            .rounded(px(match t.style {
                Style::PostHog => 10.,
                Style::Cloudflare | Style::Vercel | Style::Linear => 12.,
                _ => 14.,
            }))
            .shadow_lg()
            .overflow_hidden()
            .text_color(t.text)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let shift = event.keystroke.modifiers.shift;
                match event.keystroke.key.as_str() {
                    "down" => this.move_palette_selection(1, cx),
                    "up" => this.move_palette_selection(-1, cx),
                    "tab" => this.move_palette_selection(if shift { -1 } else { 1 }, cx),
                    "escape" => this.close_palette(window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(field)
            .child(list)
            .child(footer);
        Some(
            deferred(
                div()
                    .id("palette-backdrop")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000059))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
                    )
                    .child(A11y::new("palette", A11yRole::Dialog, tr("Commands")).scope(panel)),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }
}

/// How a palette row was chosen: Enter in the search field (`None`) is the
/// keyboard, whichever row it runs, a stream included; a click on a row is
/// whatever made it.
fn palette_choice(click: Option<&ClickEvent>) -> player_ui::Origin {
    click.map_or(player_ui::Origin::Keyboard, player_ui::Origin::of)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{LOADING_DELAY, LOADING_MIN};
    use flick_torrent::catalog::{SearchResult, SearchResults};
    use gpui::{KeyboardClickEvent, MouseClickEvent};

    #[test]
    fn enter_in_the_palette_opens_from_the_keyboard() {
        // Enter runs the selected row, a Stream row included: the open it
        // starts shows "Opening …" without an entrance.
        assert_eq!(palette_choice(None), player_ui::Origin::Keyboard);
        assert!(player_ui::Opening::new(1, palette_choice(None)).instant);
        // A row clicked with the pointer is the pointer's.
        let click = ClickEvent::Mouse(MouseClickEvent::default());
        assert_eq!(palette_choice(Some(&click)), player_ui::Origin::Pointer);
        let key = ClickEvent::Keyboard(KeyboardClickEvent::default());
        assert_eq!(palette_choice(Some(&key)), player_ui::Origin::Keyboard);
    }

    #[test]
    fn the_search_spinner_waits_then_stays_its_minimum_beside_results() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut spinner = SearchSpinner::default();
        // A search starts: nothing yet, and one wake for when the wait ends.
        assert_eq!(
            spinner.follow(1, true, t0),
            (false, Some(t0 + LOADING_DELAY))
        );
        assert!(spinner.schedule(t0 + LOADING_DELAY));
        // Frames during the wait schedule nothing more.
        let (shown, next) = spinner.follow(1, true, t0 + ms(100));
        assert!(!shown);
        assert!(!spinner.schedule(next.expect("still waiting")));
        // A timer that fires a little early wakes a frame that schedules
        // the same instant again.
        spinner.woke(t0 + LOADING_DELAY);
        let (shown, next) = spinner.follow(1, true, t0 + LOADING_DELAY - ms(1));
        assert!(!shown);
        assert!(spinner.schedule(next.expect("still waiting")));
        // It appears when the wait ends.
        let appeared = t0 + LOADING_DELAY;
        assert_eq!(spinner.follow(1, true, appeared), (true, None));
        // The results arrive a frame later: they show at once (the search
        // isn't busy any more), and the spinner stays its minimum.
        assert_eq!(
            spinner.follow(1, false, appeared + ms(16)),
            (true, Some(appeared + LOADING_MIN))
        );
        assert!(spinner.schedule(appeared + LOADING_MIN));
        assert!(spinner.follow(1, false, appeared + LOADING_MIN - ms(1)).0);
        assert_eq!(
            spinner.follow(1, false, appeared + LOADING_MIN),
            (false, None)
        );
        // A fast answer never shows it.
        let mut fast = SearchSpinner::default();
        fast.follow(2, true, t0);
        assert_eq!(fast.follow(2, false, t0 + ms(120)), (false, None));
        // Each search request waits from its own start.
        let later = t0 + ms(2000);
        assert_eq!(
            spinner.follow(3, true, later),
            (false, Some(later + LOADING_DELAY))
        );
    }

    fn result(name: &str) -> SearchResult {
        SearchResult {
            name: name.into(),
            infohash: None,
            magnet: String::new(),
            torrent_url: None,
            size_bytes: 0,
            seeders: 0,
            source: "test".into(),
            archive_id: None,
        }
    }

    fn results(names: &[&str], unavailable: &[&str]) -> SearchResults {
        SearchResults {
            items: names.iter().map(|name| result(name)).collect(),
            unavailable: unavailable.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    #[test]
    fn the_online_section_has_exactly_one_state() {
        let none = results(&[], &[]);
        let some = results(&["Big Buck Bunny"], &[]);
        let down = results(&[], &["Archive"]);
        // Not searched for this text: offer to, whatever an older search left.
        assert!(matches!(
            online_state(false, true, Some(&some), Some("old")),
            Online::Offer
        ));
        // Running with nothing back yet: searching, never "no matches".
        assert!(matches!(
            online_state(true, true, None, None),
            Online::Searching([])
        ));
        // Running with an empty partial answer: still searching.
        assert!(matches!(
            online_state(true, true, Some(&none), None),
            Online::Searching([])
        ));
        // Running with results so far: listed, still searching.
        assert!(matches!(
            online_state(true, true, Some(&some), None),
            Online::Searching([_])
        ));
        // Finished with results.
        assert!(matches!(
            online_state(true, false, Some(&some), None),
            Online::Found([_])
        ));
        // Finished empty.
        assert!(matches!(
            online_state(true, false, Some(&none), None),
            Online::NoResults
        ));
        // Failed: the reason and a retry.
        assert!(matches!(
            online_state(true, false, None, Some("offline")),
            Online::Failed(reason) if reason == "offline"
        ));
        // Nothing found because sources were down is a failure, not "none".
        assert!(matches!(
            online_state(true, false, Some(&down), None),
            Online::Failed(reason) if reason.contains("Archive")
        ));
        // Cancelled before an answer: offer again.
        assert!(matches!(
            online_state(true, false, None, None),
            Online::Offer
        ));
    }
}
