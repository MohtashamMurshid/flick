//! Library pages, navigation, downloads, and sharing.

use super::{
    chrome_ui::{
        BadgeYield, button_frame, button_look, capped_notice, dialog, flat_placeholder,
        glass_group, group, menu_item, notice, popover, row, section_title, spinner, thumbnail,
        video_glass,
    },
    palette_ui::{Online, online_state},
    *,
};
use crate::i18n::{tr, trf};
use crate::store::Sort;
use crate::theme::Backdrop;
use flick_core::library::format_bytes;
use gpui::{
    AnyElement, Asset, AssetLogger, FontWeight, ImageAssetLoader, ImageCache, Resource, Rgba,
    ScrollHandle, ScrollStrategy, UniformListScrollHandle, anchored, deferred, point, uniform_list,
};

/// Derived views and retained scroll/image state. No GPUI entity is required at construction.
#[derive(Default)]
pub(super) struct LibraryUiState {
    videos: RefCell<Option<VideoQuery>>,
    history: RefCell<Option<(u64, Rc<[PathBuf]>)>>,
    episodes: RefCell<Option<EpisodeQuery>>,
    shows: RefCell<Option<ShowQuery>>,
    show_labels: RefCell<Option<(u64, Vec<String>)>>,
    show_stats: RefCell<Option<(u64, HashMap<ElementId, usize>)>>,
    sections: RefCell<HashMap<&'static str, VirtualSection>>,
    scrolls: RefCell<HashMap<String, UniformListScrollHandle>>,
    page_scroll: ScrollHandle,
    search_scroll: ScrollHandle,
    /// The search menu list's child index of each row, as last drawn.
    pub(super) search_menu_rows: RefCell<Vec<usize>>,
    search_menu_scroll: ScrollHandle,
    pub(super) posters: Option<Entity<PosterCache>>,
    visible_posters: RefCell<HashSet<PathBuf>>,
    /// The running import's loading indicator: its notice, or its spinner
    /// on a page that draws the import itself. It shows after the loading
    /// delay and stays for the minimum, keeping the label of the import it
    /// last showed, so a quick import doesn't push the page down and back.
    import_wait: RefCell<(Wait, String)>,
    /// Whether the import's notice was drawn last frame, so it keeps its
    /// minimum only where it was already showing.
    import_notice_up: std::cell::Cell<bool>,
    /// This computer's saved transfers being checked, and the check last
    /// shown, which stays up for its minimum after the check ends.
    downloads_wait: RefCell<(Wait, Option<DownloadsEmpty>)>,
    /// Why downloads were unavailable when Retry was chosen. Kept until the
    /// retry settles, so the Retry button stays where the pointer left it.
    transfers_retry: Option<String>,
}

struct VideoQuery {
    revision: u64,
    query: String,
    filter: VideoFilter,
    sort: Sort,
    paths: Rc<[PathBuf]>,
}

struct EpisodeQuery {
    revision: u64,
    key: String,
    episodes: Rc<[(flick_core::library::Episode, PathBuf)]>,
    paths: Rc<[PathBuf]>,
}

struct ShowQuery {
    revision: u64,
    query: String,
    indices: Rc<[usize]>,
    ids: Rc<[ElementId]>,
}

#[derive(Clone)]
struct VirtualSection {
    ids: Rc<[ElementId]>,
    paths: Option<Rc<[PathBuf]>>,
    columns: usize,
    scroll: UniformListScrollHandle,
}

impl LibraryUiState {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            posters: Some(cx.new(PosterCache::new)),
            ..Self::default()
        }
    }

    pub(super) fn begin_poster_frame(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(posters) = &self.posters {
            posters.update(cx, |cache, cx| cache.begin_frame(window, cx));
        }
    }

    /// Most recently requested viewport; useful for prioritizing native poster extraction.
    pub(super) fn visible_poster_paths(&self) -> Vec<PathBuf> {
        self.visible_posters.borrow().iter().cloned().collect()
    }

    pub(super) fn record_visible_poster(&self, path: &std::path::Path) {
        self.visible_posters.borrow_mut().insert(path.to_owned());
    }

    fn begin_visible_posters(&self) {
        self.visible_posters.borrow_mut().clear();
    }

    /// Drops derived data while retaining navigation, scroll positions and poster cache.
    pub(super) fn invalidate(&self) {
        self.videos.borrow_mut().take();
        self.history.borrow_mut().take();
        self.episodes.borrow_mut().take();
        self.shows.borrow_mut().take();
        self.show_labels.borrow_mut().take();
        self.show_stats.borrow_mut().take();
    }

    fn video_paths(
        &self,
        data: &crate::store::Settings,
        query: &str,
        filter: VideoFilter,
    ) -> Rc<[PathBuf]> {
        let revision = data.revision();
        let query = query.to_lowercase();
        let sort = data.library_view.sort;
        let mut cache = self.videos.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.revision == revision
            && cached.query == query
            && cached.sort == sort
            && cached.filter == filter
        {
            return cached.paths.clone();
        }
        let paths = data
            .sorted_library(sort)
            .into_iter()
            .filter(|video| {
                data.normalized_title(&video.path)
                    .is_some_and(|title| title.contains(&query))
            })
            .filter(|video| match filter {
                VideoFilter::All => true,
                VideoFilter::Unwatched => !data.watched(&video.path),
                VideoFilter::InProgress => data.resume_position(&video.path) > 0.,
            })
            .map(|video| video.path.clone())
            .collect::<Rc<[PathBuf]>>();
        *cache = Some(VideoQuery {
            revision,
            query,
            sort,
            filter,
            paths: paths.clone(),
        });
        paths
    }
    fn show_unwatched(
        &self,
        data: &crate::store::Settings,
        show: &flick_core::library::Show,
    ) -> usize {
        let revision = data.revision();
        let mut stats = self.show_stats.borrow_mut();
        if !stats
            .as_ref()
            .is_some_and(|(old_revision, _)| *old_revision == revision)
        {
            *stats = Some((
                revision,
                data.shows()
                    .iter()
                    .map(|show| {
                        (
                            show_id(show),
                            show.episodes
                                .iter()
                                .filter(|(_, path)| !data.watched(path))
                                .count(),
                        )
                    })
                    .collect(),
            ));
        }
        stats
            .as_ref()
            .unwrap()
            .1
            .get(&show_id(show))
            .copied()
            .unwrap_or(0)
    }

    fn scroll(&self, key: &str) -> UniformListScrollHandle {
        self.scrolls
            .borrow_mut()
            .entry(key.to_owned())
            .or_default()
            .clone()
    }

    fn register(
        &self,
        section: &'static str,
        ids: Rc<[ElementId]>,
        columns: usize,
        scroll: UniformListScrollHandle,
    ) {
        self.sections.borrow_mut().insert(
            section,
            VirtualSection {
                ids,
                paths: None,
                columns,
                scroll,
            },
        );
    }
}

const POSTER_CACHE_CAPACITY: usize = 96;

/// The decoder task belongs to its cache entry: eviction cancels pending work,
/// and loaded textures are explicitly removed from every GPUI window.
pub(super) struct PosterCache {
    entries: HashMap<Resource, PosterEntry>,
    lru: PosterLru,
    weak: gpui::WeakEntity<Self>,
    generation: u64,
    protected: HashSet<Resource>,
    requested: HashSet<Resource>,
}

enum PosterEntry {
    Loading {
        generation: u64,
        _task: gpui::Task<()>,
    },
    Loaded(Result<Arc<RenderImage>, gpui::ImageCacheError>),
}

#[derive(Default)]
struct PosterLru(std::collections::VecDeque<Resource>);

impl PosterLru {
    #[cfg(test)]
    fn touch(&mut self, resource: &Resource) -> Option<Resource> {
        self.touch_protected(resource, &HashSet::new())
    }

    fn touch_protected(
        &mut self,
        resource: &Resource,
        protected: &HashSet<Resource>,
    ) -> Option<Resource> {
        let evicted = if let Some(index) = self.0.iter().position(|entry| entry == resource) {
            self.0.remove(index);
            None
        } else if self.0.len() >= POSTER_CACHE_CAPACITY {
            // A viewport can exceed the warm-cache budget on a large display.
            // Never evict a poster still needed by this or the preceding frame.
            self.0
                .iter()
                .position(|entry| !protected.contains(entry))
                .and_then(|index| self.0.remove(index))
        } else {
            None
        };
        self.0.push_back(resource.clone());
        evicted
    }
}

impl PosterCache {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.on_release(|cache, cx| {
            for (_, entry) in std::mem::take(&mut cache.entries) {
                if let PosterEntry::Loaded(Ok(image)) = entry {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        Self {
            entries: HashMap::new(),
            lru: PosterLru::default(),
            weak: cx.entity().downgrade(),
            generation: 0,
            protected: HashSet::new(),
            requested: HashSet::new(),
        }
    }

    fn begin_frame(&mut self, window: &mut Window, cx: &mut App) {
        self.protected = std::mem::take(&mut self.requested);
        let capacity = POSTER_CACHE_CAPACITY.max(self.protected.len());
        while self.lru.0.len() > capacity {
            let Some(index) = self
                .lru
                .0
                .iter()
                .position(|entry| !self.protected.contains(entry))
            else {
                break;
            };
            let resource = self.lru.0[index].clone();
            self.remove(&resource, window, cx);
        }
    }

    fn remove(&mut self, resource: &Resource, window: &mut Window, cx: &mut App) {
        if let Some(PosterEntry::Loaded(Ok(image))) = self.entries.remove(resource) {
            cx.drop_image(image, Some(window));
        }
        self.lru.0.retain(|entry| entry != resource);
    }
}

impl ImageCache for PosterCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, gpui::ImageCacheError>> {
        self.requested.insert(resource.clone());
        self.protected.insert(resource.clone());
        if let Some(evicted) = self.lru.touch_protected(resource, &self.protected) {
            self.remove(&evicted, window, cx);
        }
        if let Some(entry) = self.entries.get(resource) {
            return match entry {
                PosterEntry::Loaded(result) => Some(result.clone()),
                PosterEntry::Loading { .. } => None,
            };
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let future = AssetLogger::<ImageAssetLoader>::load(resource.clone(), cx);
        let decode = cx.background_executor().spawn(future);
        let weak = self.weak.clone();
        let resource = resource.clone();
        let loaded_resource = resource.clone();
        let view = window.current_view();
        let task = window.spawn(cx, async move |cx| {
            let result = decode.await;
            let _ = weak.update(cx, |cache, _| {
                if matches!(cache.entries.get(&loaded_resource), Some(PosterEntry::Loading { generation: current, .. }) if *current == generation) {
                    cache.entries.insert(loaded_resource, PosterEntry::Loaded(result));
                }
            });
            cx.on_next_frame(move |_, cx| cx.notify(view));
        });
        self.entries.insert(
            resource,
            PosterEntry::Loading {
                generation,
                _task: task,
            },
        );
        None
    }
}

fn video_id(section: &'static str, path: &std::path::Path) -> ElementId {
    ElementId::from((section, gpui::hash(&path)))
}

fn show_id(show: &flick_core::library::Show) -> ElementId {
    ElementId::from((
        "show",
        gpui::hash(
            &show
                .episodes
                .first()
                .map(|(episode, _)| episode.show_key())
                .unwrap_or_else(|| show.title.clone()),
        ),
    ))
}

pub(super) fn first_visible_row(
    scroll: &UniformListScrollHandle,
    row_height: Pixels,
    rows: usize,
) -> usize {
    let state = scroll.0.borrow();
    if let Some(target) = &state.deferred_scroll_to_item {
        return target.item_index.min(rows.saturating_sub(1));
    }
    let top = -f32::from(state.base_handle.offset().y);
    ((top / f32::from(row_height).max(1.)).floor().max(0.) as usize).min(rows.saturating_sub(1))
}

/// Height of macOS 27's scroll edge, where scrolled content fades out
/// under the toolbar or under the controls above a list.
const SCROLL_EDGE: f32 = 20.;

/// macOS 27's scroll edge: `color` at the top of a scrolled area fading to
/// nothing, in place of a hairline. Shown only once the area has scrolled,
/// and only in the macOS style.
fn scroll_edge(t: &Theme, color: Rgba, scrolled: bool) -> Option<Div> {
    (t.style == Style::Mac && scrolled).then(|| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(SCROLL_EDGE))
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(color, 0.),
                gpui::linear_color_stop(Rgba { a: 0., ..color }, 1.),
            ))
    })
}

fn list_scrolled(scroll: &UniformListScrollHandle) -> bool {
    scroll.0.borrow().base_handle.offset().y < px(0.)
}

/// A virtual list under its scroll edge, in the macOS style.
fn with_list_edge(t: &Theme, list: AnyElement, scrolled: bool) -> AnyElement {
    if t.style != Style::Mac {
        return list;
    }
    v_flex()
        .relative()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .child(list)
        .children(scroll_edge(t, t.window, scrolled))
        .into_any_element()
}

fn action_id(section: &'static str, path: &std::path::Path, slot: FocusSlot) -> ElementId {
    SharedString::from(format!("{section}:{slot:?}:{}", gpui::hash(&path))).into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusSlot {
    Primary,
    Remove,
    Delete,
}

/// Where a style puts a video's Remove and Delete… actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardActions {
    /// Two buttons under the card.
    Buttons,
    /// One More button beside the title that opens the card's menu, as
    /// Geist's project cards and Kumo's resource lists do.
    MoreBesideTitle,
    /// macOS: one glass More button over the poster's corner, or at the end
    /// of a list row, that appears on hover or keyboard focus and opens the
    /// card's menu. It is drawn over the card, so nothing moves when it
    /// appears.
    MoreOnHover,
}

fn card_actions(t: &Theme) -> CardActions {
    match t.style {
        Style::Vercel | Style::Cloudflare => CardActions::MoreBesideTitle,
        Style::Mac => CardActions::MoreOnHover,
        _ => CardActions::Buttons,
    }
}

/// Whether a style keeps a card's actions in a More menu instead of
/// buttons. Its one button holds the Remove focus slot.
fn more_menu(t: &Theme) -> bool {
    card_actions(t) != CardActions::Buttons
}

/// Whether a hover-revealed More button shows without the pointer: while
/// it or its card has keyboard focus, or while the card's menu is open.
fn more_revealed(focused: bool, menu_open: bool) -> bool {
    focused || menu_open
}

/// `el`, shown only while `group` is hovered unless `revealed`. Only its
/// opacity changes, so it keeps its place and size either way.
fn reveal_on_hover(el: Div, group: SharedString, revealed: bool) -> Div {
    if revealed {
        el
    } else {
        el.opacity(0.).group_hover(group, |s| s.opacity(1.))
    }
}

/// Raycast's hovered grid item: a 2 px ring at 40% of the text color just
/// inside the poster, with a 1 px ring of the page color inside it, so the
/// ring shows on dark and light posters alike. It shows only while `group`
/// is hovered, over the poster and outside the card's layout.
fn grid_hover_ring(t: &Theme, group: SharedString) -> Div {
    let page = if t.dark {
        rgba(0x00000066)
    } else {
        rgba(0xffffff66)
    };
    let radius = t.card_radius - 1.;
    reveal_on_hover(
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .border_2()
            .border_color(Rgba { a: 0.4, ..t.text })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius - 2.))
                    .border_1()
                    .border_color(page),
            ),
        group,
        false,
    )
}

/// The glass that holds a macOS card's More button over the poster's badge
/// corner. It is positioned over the poster, outside the card's layout.
fn poster_more_glass() -> Div {
    video_glass(div())
        .absolute()
        .top(px(5.))
        .right(px(5.))
        .rounded_full()
}

fn tab_target(
    index: usize,
    count: usize,
    slot: FocusSlot,
    reverse: bool,
    actions: bool,
) -> Option<(usize, FocusSlot)> {
    use FocusSlot::*;
    match (slot, reverse, actions) {
        (Primary, false, true) => Some((index, Remove)),
        (Remove, false, true) => Some((index, Delete)),
        (Delete, true, true) => Some((index, Remove)),
        (Remove, true, true) => Some((index, Primary)),
        (_, true, _) => index
            .checked_sub(1)
            .map(|index| (index, if actions { Delete } else { Primary })),
        (_, false, _) => (index + 1 < count).then_some((index + 1, Primary)),
    }
}

/// [`tab_target`] for a card whose actions are one More button (`single`):
/// it holds the Remove slot, and Tab leaves it as it would leave Delete.
fn card_tab_target(
    index: usize,
    count: usize,
    slot: FocusSlot,
    reverse: bool,
    actions: bool,
    single: bool,
) -> Option<(usize, FocusSlot)> {
    let slot = if single && slot == FocusSlot::Remove && !reverse {
        FocusSlot::Delete
    } else {
        slot
    };
    tab_target(index, count, slot, reverse, actions).map(|(index, slot)| {
        if single && slot == FocusSlot::Delete {
            (index, FocusSlot::Remove)
        } else {
            (index, slot)
        }
    })
}

/// Half-open card range covered by a virtual grid row, including a partial last row.
fn grid_row_range(row: usize, columns: usize, count: usize) -> std::ops::Range<usize> {
    let start = row.saturating_mul(columns).min(count);
    start..start.saturating_add(columns).min(count)
}

fn validate_library_files(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<String>) {
    let mut videos = Vec::with_capacity(paths.len());
    let mut errors = Vec::new();
    for path in paths {
        match crate::music::canonical_media(&path) {
            Ok(path) => videos.push(path),
            Err(error) => errors.push(trf(
                "Could not add {0}: {1}",
                &[&path.display(), &format_args!("{:#}", error)],
            )),
        }
    }
    (videos, errors)
}

/// Adding files to the library: one state for the welcome screen, the
/// empty library pages, and the notices, so they never disagree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Import {
    #[default]
    Idle,
    /// `jobs` imports are running; the first started at `since`. `folder`
    /// names the folder being scanned, when there is exactly one.
    Running {
        since: Instant,
        jobs: u32,
        folder: Option<String>,
    },
    /// The last import into an empty library found no supported videos.
    /// It says so on `page` until the library or recent list changes (the
    /// store's `revision`) or the user leaves that page.
    NothingFound {
        folder: Option<String>,
        revision: u64,
        page: Page,
    },
}

/// What "nothing found" lapses to.
static IMPORT_IDLE: Import = Import::Idle;

impl Import {
    pub(super) fn running(&self) -> bool {
        matches!(self, Import::Running { .. })
    }

    /// The import as `page` should draw it, with the store at `revision`:
    /// "nothing found" is stale once the library or recent list changed, or
    /// on any page but the one it was found on.
    fn current(&self, revision: u64, page: Page) -> &Import {
        match self {
            Import::NothingFound {
                revision: found,
                page: on,
                ..
            } if *found != revision || *on != page => &IMPORT_IDLE,
            import => import,
        }
    }

    /// The user left the page: "nothing found" is done.
    pub(super) fn left_page(&mut self) {
        if matches!(self, Import::NothingFound { .. }) {
            *self = Import::Idle;
        }
    }

    /// Another import starts. Returns true when it's the first one running.
    fn start(&mut self, folder: Option<String>, now: Instant) -> bool {
        match self {
            Import::Running {
                jobs,
                folder: shown,
                ..
            } => {
                *jobs += 1;
                // Two folders at once: name neither.
                *shown = None;
                false
            }
            _ => {
                *self = Import::Running {
                    since: now,
                    jobs: 1,
                    folder,
                };
                true
            }
        }
    }

    /// One import finishes. Returns true when none is left running.
    fn finish(&mut self) -> bool {
        match self {
            Import::Running { jobs, .. } if *jobs > 1 => {
                *jobs -= 1;
                false
            }
            _ => {
                *self = Import::Idle;
                true
            }
        }
    }

    /// One import finishes with `outcome`, the store at `revision` and the
    /// user on `page`. When it was the last and found nothing, it says so
    /// on that page, whatever the library already holds. Returns the
    /// status for anything else.
    fn finish_with(&mut self, outcome: ImportOutcome, revision: u64, page: Page) -> Option<String> {
        let last = self.finish();
        match outcome {
            ImportOutcome::NothingFound { folder } if last => {
                *self = Import::NothingFound {
                    folder,
                    revision,
                    page,
                };
                None
            }
            outcome => outcome.status(),
        }
    }
}

/// Moves `page` to `to`. Leaving a page ends its "nothing found", so
/// coming back doesn't bring it back.
pub(super) fn change_page(page: &mut Page, import: &mut Import, to: Page) {
    if *page != to {
        import.left_page();
    }
    *page = to;
}

/// What one finished import tells the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ImportOutcome {
    /// New videos joined the library.
    Added(usize),
    /// Every video found was already in the library.
    AlreadyAdded,
    /// No supported video at all: say so, and offer another folder.
    NothingFound { folder: Option<String> },
    /// Errors or torrent files speak for themselves.
    Quiet,
}

impl ImportOutcome {
    /// `found` videos were scanned or picked and `added` of them were new.
    /// `folder` names the one folder imported, if there was exactly one.
    fn of(
        found: usize,
        added: usize,
        folder: Option<String>,
        errors: usize,
        torrents: usize,
    ) -> Self {
        if added > 0 {
            ImportOutcome::Added(added)
        } else if found > 0 {
            ImportOutcome::AlreadyAdded
        } else if errors > 0 || torrents > 0 {
            ImportOutcome::Quiet
        } else {
            ImportOutcome::NothingFound { folder }
        }
    }

    /// The confirmation for the status line, if any.
    fn status(&self) -> Option<String> {
        match self {
            ImportOutcome::Added(1) => Some(tr("Added 1 file").into()),
            ImportOutcome::Added(count) => Some(trf("Added {0} files", &[&count])),
            ImportOutcome::AlreadyAdded => Some(tr("Already in your library").into()),
            ImportOutcome::NothingFound { folder } => Some(nothing_found(folder.as_deref())),
            ImportOutcome::Quiet => None,
        }
    }
}

/// The import as a page draws it, timing applied.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ImportShown {
    Idle,
    /// Adding files; `indicator` once past the loading delay (the spinner
    /// or the notice), and while it stays its minimum after the import,
    /// which has then `ended`.
    Running {
        label: String,
        indicator: bool,
        ended: bool,
    },
    /// The last import into the empty library found nothing in this folder.
    NothingFound(Option<String>),
}

impl ImportShown {
    /// `import` as the page should draw it, `label` naming the import the
    /// indicator last showed, and `indicator` whether it is up.
    fn of(import: &Import, label: &str, indicator: bool) -> Self {
        match import {
            Import::Running { .. } => ImportShown::Running {
                label: label.to_owned(),
                indicator,
                ended: false,
            },
            // The spinner or notice keeps its minimum after the import ends,
            // before "nothing found" or the idle state replaces it.
            _ if indicator => ImportShown::Running {
                label: label.to_owned(),
                indicator,
                ended: true,
            },
            Import::NothingFound { folder, .. } => ImportShown::NothingFound(folder.clone()),
            Import::Idle => ImportShown::Idle,
        }
    }
}

/// Whether `page` draws the import in its own empty state, so the notices
/// leave it out: Home while it draws the empty library (`home_empty`), All
/// Videos while the library is empty, and Shows while it has no shows to
/// list. Every other page gets the notice.
fn draws_import(page: Page, home_empty: bool, library_empty: bool, no_shows: bool) -> bool {
    match page {
        Page::Home => home_empty,
        Page::Videos => library_empty,
        Page::Shows => no_shows,
        _ => false,
    }
}

/// Whether Home draws the empty library under Recently Added: no local
/// video to list there, unless paired libraries fill Home instead.
fn home_draws_empty(library_empty: bool, paired: bool, any_listed: bool) -> bool {
    !(library_empty && paired) && !any_listed
}

/// The import's notice on a page that doesn't draw the import: its label
/// once the indicator is up, or "nothing found" (with Choose Another
/// Folder, the `true`). After the import ends, the notice stays its
/// minimum only if it was `up`: an import that the welcome screen or an
/// empty page was showing doesn't flash a notice over the videos it added.
fn import_notice_text(
    shown: ImportShown,
    page_draws_import: bool,
    up: bool,
) -> Option<(String, bool)> {
    match shown {
        _ if page_draws_import => None,
        ImportShown::Running {
            label,
            indicator: true,
            ended,
        } if !ended || up => Some((label, false)),
        ImportShown::NothingFound(folder) => Some((nothing_found(folder.as_deref()), true)),
        _ => None,
    }
}

/// One frame of the import's notice: [`import_notice_text`], given whether
/// the notice was `up` last frame, which this then updates.
fn import_notice_frame(
    shown: ImportShown,
    page_draws_import: bool,
    up: &std::cell::Cell<bool>,
) -> Option<(String, bool)> {
    let notice = import_notice_text(shown, page_draws_import, up.get());
    up.set(notice.is_some());
    notice
}

/// "No supported media in Holiday 2024".
fn nothing_found(folder: Option<&str>) -> String {
    match folder {
        Some(folder) => trf("No supported media in {0}", &[&folder]),
        None => tr("No supported media found").into(),
    }
}

/// A folder's name for messages, or its whole path at a volume's root.
fn folder_label(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The one folder among dropped or opened paths, if there is exactly one
/// and nothing else.
fn single_folder(paths: &[PathBuf]) -> Option<String> {
    match paths {
        [path] if path.is_dir() => Some(folder_label(path)),
        _ => None,
    }
}

/// The state of this computer's transfers, from the one source that knows:
/// still being restored, failed to start (and maybe being retried), or
/// ready with none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DownloadsEmpty {
    Restoring,
    /// `retrying` while a Retry chosen for `message` is still checking.
    Unavailable {
        message: String,
        retrying: bool,
    },
    Empty,
}

impl DownloadsEmpty {
    /// `retry` is the reason Retry was chosen for, while that retry runs.
    pub(super) fn of(
        availability: &crate::services::TransferAvailability,
        transfers_known: bool,
        retry: Option<&str>,
    ) -> Self {
        use crate::services::TransferAvailability;
        match (availability, retry) {
            (TransferAvailability::Unavailable { message, .. }, _) => DownloadsEmpty::Unavailable {
                message: message.clone(),
                retrying: false,
            },
            (TransferAvailability::Ready, _) if transfers_known => DownloadsEmpty::Empty,
            // A retry keeps the unavailable state, and its Retry button,
            // in place while it checks.
            (_, Some(message)) => DownloadsEmpty::Unavailable {
                message: message.to_owned(),
                retrying: true,
            },
            // Checking, or started but the saved list hasn't arrived.
            _ => DownloadsEmpty::Restoring,
        }
    }

    /// A check in progress, which waits for the loading delay before it
    /// shows and then stays for the minimum.
    fn checking(&self) -> bool {
        matches!(
            self,
            DownloadsEmpty::Restoring | DownloadsEmpty::Unavailable { retrying: true, .. }
        )
    }
}

/// What this computer's transfers show once timing is applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DownloadsView {
    /// A check under the loading delay: its space is kept, blank, so
    /// neither "No transfers yet" nor a spinner flashes.
    Reserved,
    /// "Checking saved downloads…"
    Restoring,
    /// Why downloads are unavailable, with Retry. While `retrying`, the
    /// button stays put and says so; `spinner` joins after the delay.
    Unavailable {
        message: String,
        retrying: bool,
        spinner: bool,
    },
    Empty,
}

/// What to draw for `local` when the check indicator is `shown` (past its
/// delay, or held for its minimum), `last_check` is the check it showed,
/// and `rows` whether this computer has transfers to list.
///
/// A settled answer replaces the indicator at once: a failure, with its
/// current reason and Retry, transfers to list, or a retry that worked.
/// Only an empty answer to a first check waits out the indicator's
/// minimum, so "Checking saved downloads…" never flashes before "No
/// transfers yet". A retry's indicator is the notice that was already up,
/// so nothing flashes when it goes, and keeping it would say downloads
/// are unavailable after they came back.
fn downloads_view(
    local: &DownloadsEmpty,
    rows: bool,
    shown: bool,
    last_check: Option<&DownloadsEmpty>,
) -> DownloadsView {
    let check = match local {
        _ if local.checking() => Some(local),
        DownloadsEmpty::Empty if shown && !rows => {
            last_check.filter(|check| matches!(check, DownloadsEmpty::Restoring))
        }
        _ => None,
    };
    match (check, local) {
        (Some(DownloadsEmpty::Restoring), _) if shown => DownloadsView::Restoring,
        (Some(DownloadsEmpty::Restoring), _) => DownloadsView::Reserved,
        (Some(DownloadsEmpty::Unavailable { message, .. }), _) => DownloadsView::Unavailable {
            message: message.clone(),
            retrying: true,
            spinner: shown,
        },
        (_, DownloadsEmpty::Unavailable { message, .. }) => DownloadsView::Unavailable {
            message: message.clone(),
            retrying: false,
            spinner: false,
        },
        _ => DownloadsView::Empty,
    }
}

/// Whether the Downloads layout draws this computer's check: the empty
/// state when the page has nothing else, or the line under this
/// computer's name when other machines are paired and it has no rows.
/// Only a check drawn there is held for its minimum.
fn draws_local_check(draws_empty: bool, paired: bool, no_local_rows: bool) -> bool {
    draws_empty || (paired && no_local_rows)
}

/// A loading state on [`crate::motion::Delayed`] that also knows when its
/// answer next changes by time alone, so the view asks for one redraw then
/// instead of drawing every frame or guessing with a fixed timer.
#[derive(Clone, Debug, Default)]
pub(super) struct Wait {
    delayed: crate::motion::Delayed,
    /// When the last redraw timer fires.
    armed: Option<Instant>,
}

/// How far past a change its redraw lands, and the shortest redraw timer:
/// a change already due redraws after this, never at once, so the timer
/// can't spin.
const REDRAW_SLACK: Duration = Duration::from_millis(4);

impl Wait {
    /// Feeds whether the work is busy now; returns whether to show it.
    pub(super) fn update(&mut self, busy: bool) -> bool {
        self.delayed.update(busy)
    }

    /// Whether the indicator is up, as of the last `update`.
    pub(super) fn visible(&self) -> bool {
        self.delayed.visible()
    }

    /// How long to wait before drawing again, unless a timer already set
    /// fires first (its redraw arms the next one). The change comes from
    /// the instants the delay itself recorded, so the redraw can't land
    /// before it.
    fn arm(&mut self, now: Instant) -> Option<Duration> {
        let due = (self.delayed.next_change()? + REDRAW_SLACK).max(now + REDRAW_SLACK);
        if self.armed.is_some_and(|armed| armed > now && armed <= due) {
            return None;
        }
        self.armed = Some(due);
        Some(due - now)
    }
}

/// Draws the view again when `wait` next changes by time alone.
pub(super) fn redraw_when_due(wait: &mut Wait, cx: &Context<Flick>) {
    if let Some(delay) = wait.arm(Instant::now()) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

impl Flick {
    /// Called when a poster artifact is replaced/deleted, if its path is known.
    pub(super) fn evict_library_poster(
        &mut self,
        poster: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(cache) = &self.library_ui_state.posters {
            let resource = Resource::from(poster.to_owned());
            cache.update(cx, |cache, cx| cache.remove(&resource, window, cx));
        }
    }

    /// Validate dropped/open-with batches on the executor before applying one model change.
    pub(super) fn import_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let folder = single_folder(&paths);
        // Torrent files go to the torrent flow, which reports for itself.
        let adds_videos = paths.iter().any(|path| {
            !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("torrent"))
        });
        if adds_videos {
            self.begin_import(folder.clone(), cx);
        }
        let cache = super::thumbnail_cache();
        cx.spawn_in(window, async move |this, cx| {
            let (media, torrents, errors) = cx
                .background_executor()
                .spawn(async move {
                    let mut videos = Vec::new();
                    let mut torrents = Vec::new();
                    let mut errors = Vec::new();
                    for path in paths {
                        if path
                            .extension()
                            .is_some_and(|v| v.eq_ignore_ascii_case("torrent"))
                        {
                            torrents.push(path);
                        } else if path.is_dir() {
                            match crate::music::scan_media(&path) {
                                Ok(found) => videos.extend(found),
                                Err(error) => errors.push(trf(
                                    "Could not add {0}: {1}",
                                    &[&path.display(), &format_args!("{:#}", error)],
                                )),
                            }
                        } else {
                            match crate::music::canonical_media(&path) {
                                Ok(path) => videos.push(path),
                                Err(error) => errors.push(trf(
                                    "Could not add {0}: {1}",
                                    &[&path.display(), &format_args!("{:#}", error)],
                                )),
                            }
                        }
                    }
                    (
                        crate::music::MediaImport::read(videos, cache.as_deref()),
                        torrents,
                        errors,
                    )
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                let counts = (media.len(), errors.len(), torrents.len());
                let added = this.add_imported(media, cx);
                this.resolve_imported_torrents(torrents, errors, cx);
                this.persist();
                let (found, errors, torrents) = counts;
                if adds_videos {
                    this.finish_import(
                        ImportOutcome::of(found, added, folder, errors, torrents),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// An import starts. The welcome screen or the empty library says so at
    /// once; the spinner or the notice joins after the loading delay.
    fn begin_import(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.import.start(folder, Instant::now());
        self.feed_import_wait(cx);
        cx.notify();
    }

    /// Starts or stops the import indicator's clock with the import itself,
    /// so its delay and minimum hold even while no page draws it, and
    /// draws again when it next changes.
    fn feed_import_wait(&self, cx: &Context<Self>) {
        let mut wait = self.library_ui_state.import_wait.borrow_mut();
        let (wait, label) = &mut *wait;
        if let Import::Running { folder, .. } = &self.import {
            *label = adding_label(folder.as_deref());
        }
        wait.update(self.import.running());
        redraw_when_due(wait, cx);
    }

    /// The import as the current page draws it. A running import (or one
    /// that just ended, while its indicator stays its minimum) has its
    /// label and whether its loading indicator is up.
    fn import_shown(&self, cx: &Context<Self>) -> ImportShown {
        self.feed_import_wait(cx);
        let wait = self.library_ui_state.import_wait.borrow();
        let (wait, label) = &*wait;
        ImportShown::of(
            self.import.current(self.store.data.revision(), self.page),
            label,
            wait.visible(),
        )
    }

    /// Whether this page draws the import in its own empty state.
    fn page_draws_import(&self) -> bool {
        if self.page == Page::Music {
            return self.store.data.music.is_empty();
        }
        draws_import(
            self.page,
            self.page == Page::Home && self.home_draws_empty(),
            self.store.data.library.is_empty(),
            self.search_words().is_empty() && self.store.data.shows().is_empty(),
        )
    }

    /// Whether Home draws the empty library, and so the import in it.
    fn home_draws_empty(&self) -> bool {
        let data = &self.store.data;
        home_draws_empty(
            data.library.is_empty(),
            !data.remote.servers.is_empty(),
            data.library
                .iter()
                .any(|v| data.normalized_title(&v.path).is_some()),
        )
    }

    /// Adds media and returns how many files were new.
    fn add_imported(&mut self, media: crate::music::MediaImport, cx: &mut Context<Self>) -> usize {
        if media.len() == 0 {
            return 0;
        }
        let before = self.store.data.library.len() + self.store.data.music.len();
        self.library_files_restored(media.videos.iter());
        self.store.data.restore_videos(media.videos);
        if !media.songs.is_empty() {
            self.store.data.import_music(media.songs);
            self.rebuild_music();
            self.maintain_library_cache();
        }
        self.library_changed(cx);
        (self.store.data.library.len() + self.store.data.music.len()).saturating_sub(before)
    }

    /// One import finished. "Nothing found" stays on the page it finished
    /// on, in its empty state or its notice, with a way to choose another
    /// folder; what it added shows in the library.
    fn finish_import(&mut self, outcome: ImportOutcome, cx: &mut Context<Self>) {
        let status = self
            .import
            .finish_with(outcome, self.store.data.revision(), self.page);
        self.feed_import_wait(cx);
        if let Some(status) = status {
            self.show_status(status);
        }
        cx.notify();
    }

    /// Every page change goes through here, so what belonged to the page
    /// being left goes with it.
    pub(super) fn set_page(&mut self, page: Page) {
        // A finished import's notice keeps its minimum only on the page
        // that showed it; it doesn't follow the user to another page.
        if self.page != page {
            self.library_ui_state.import_notice_up.set(false);
            // A page opens at its top, not where the last page was scrolled.
            self.scroll_page_to_top();
            // A shortcut waiting for its new keys stops waiting once its
            // page is gone, as does a row waiting to be scrolled to.
            self.capturing = None;
            self.settings_reveal = None;
        }
        // Settings' Library button goes back here.
        if !matches!(page, Page::Settings | Page::Shortcuts | Page::Messages) {
            self.library_page = page;
        }
        change_page(&mut self.page, &mut self.import, page);
    }

    pub(super) fn page_scroll(&self) -> &ScrollHandle {
        &self.library_ui_state.page_scroll
    }

    pub(super) fn scroll_page_to_top(&self) {
        self.library_ui_state
            .page_scroll
            .set_offset(gpui::point(px(0.), px(0.)));
    }

    /// Keep the single metadata request/chooser flow and report every file not admitted.
    fn resolve_imported_torrents(
        &mut self,
        torrents: Vec<PathBuf>,
        mut errors: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut not_started = torrents.len();
        if !self.resolving
            && !self.quitting
            && let Some(path) = torrents.into_iter().next()
        {
            self.resolve(flick_torrent::TorrentInput::File(path), cx);
            if self.resolving || self.remote_ui.save_to.remote_torrent.is_some() {
                not_started -= 1;
            }
            // Resolve clears the previous error; preserve any new admission failure.
            if let Some(error) = self.error.take() {
                errors.push(error);
            }
        }
        if not_started > 0 {
            let files = if not_started == 1 {
                tr("file was")
            } else {
                tr("files were")
            };
            errors.push(trf("{0} torrent {1} not started. Open torrent files one at a time and retry when Flick is ready.", &[&not_started, &files]));
        }
        if !errors.is_empty() {
            self.error = Some(errors.join("\n"));
        }
    }

    pub(super) fn send(&mut self, command: ServiceCommand, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        if let ServiceCommand::Remove { id, delete_files } = &command {
            if !self.transfers_known
                || self.downloads.iter().any(|download| {
                    &download.infohash == id
                        && matches!(download.state, flick_torrent::TransferState::Checking)
                })
            {
                self.error = Some(
                    tr("Wait for downloads to finish checking before removing this transfer.")
                        .into(),
                );
                cx.notify();
                return;
            }
            if !delete_files
                && self.downloads.iter().any(|download| {
                    &download.infohash == id
                        && matches!(download.state, flick_torrent::TransferState::Error)
                })
            {
                self.error = Some(
                    tr("Resume this transfer in Downloads so its files can be verified, then retry Remove · Keep Files. Your files and their transfer were kept.").into(),
                );
                cx.notify();
                return;
            }
            // Keep Files is another ownership-release path. Its incomplete
            // destinations need the same durable protection as library Delete.
            if let Some(download) = self
                .downloads
                .iter()
                .find(|download| &download.infohash == id)
            {
                for file in &download.files {
                    if !file.selected
                        || file.verified_bytes != file.length
                        || matches!(
                            download.state,
                            flick_torrent::TransferState::Checking
                                | flick_torrent::TransferState::Error
                        )
                    {
                        self.store
                            .data
                            .quarantine_torrent_file(&file.path, id, file.index);
                    }
                }
            }
            if let Err(error) = self.store.queue_save() {
                self.error = Some(trf(
                    "Could not save verification state. The transfer was kept: {0}",
                    &[&error],
                ));
                cx.notify();
                return;
            }
            let barrier = self.store.save_barrier();
            self.transfers_changed(cx);
            let save = cx
                .background_executor()
                .spawn(async move { barrier.wait() });
            cx.spawn(async move |this, cx| {
                let saved = save.await;
                let _ = this.update(cx, |this, cx| {
                    match saved {
                        Ok(()) => {
                            if let Err(error) = this.services.send(command) {
                                this.error = Some(error);
                            }
                        }
                        Err(error) => {
                            this.error = Some(trf(
                                "Could not save verification state. The transfer was kept: {0}",
                                &[&error],
                            ))
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        if let Err(error) = self.services.send(command) {
            self.error = Some(error);
            self.resolving = false;
        }
        cx.notify();
    }

    pub(super) fn search(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_owned();
        if self.search_link(&query, cx) {
            return;
        }
        if is_torrent_link(&query) {
            // Its files open on Downloads; the menu would cover them.
            self.search_menu = false;
            self.resolve(flick_torrent::TorrentInput::Magnet(query), cx);
            return;
        }
        // The search menu says how many characters an online search needs.
        if query.chars().count() < MIN_ONLINE_QUERY || self.quitting {
            return;
        }
        self.search_generation += 1;
        self.search_results = None;
        self.error = None;
        let sent = self.services.send(ServiceCommand::Search {
            generation: self.search_generation,
            query,
        });
        // A search that never reached the services is over: it shows where
        // it started, as failed with Try Again, instead of searching forever.
        (self.searching, self.search_error) = submitted(sent);
        cx.notify();
    }

    /// Resolves a torrent on the Save to choice for torrents: this Mac or
    /// a paired server.
    pub(super) fn resolve(&mut self, input: flick_torrent::TorrentInput, cx: &mut Context<Self>) {
        if self.resolving {
            return;
        }
        let machine = self
            .remote
            .destination(&self.store.data, crate::remote_client::Sheet::Torrent);
        self.resolve_on(input, machine, cx);
    }

    /// Resolves a torrent with this Mac's transfer session.
    pub(super) fn resolve_locally(
        &mut self,
        input: flick_torrent::TorrentInput,
        cx: &mut Context<Self>,
    ) {
        if self.resolving {
            return;
        }
        self.resolving = true;
        self.pending_torrent = None;
        self.error = None;
        if self.view == View::Player {
            self.persist();
            self.property("pause", "yes", cx);
        }
        self.view = View::Library;
        self.set_page(Page::Downloads);
        self.send(ServiceCommand::Resolve(input), cx);
    }

    pub(super) fn poll_services(&mut self, cx: &mut Context<Self>) {
        let events = self.services.drain().collect::<Vec<_>>();
        let changed = !events.is_empty();
        for event in events {
            let banner = event_banner(
                &event,
                &self.transfer_availability,
                self.library_ui_state.transfers_retry.as_deref(),
            );
            match event {
                ServiceEvent::Search {
                    generation,
                    result,
                    done,
                } if generation == self.search_generation => {
                    self.searching = !done;
                    // Shown in the search menu, where the search started.
                    match result {
                        Ok(result) => self.search_results = Some(result),
                        Err(error) => self.search_error = Some(error),
                    }
                }
                ServiceEvent::Search { .. } => {}
                ServiceEvent::Subtitles { generation, result }
                    if generation == self.subtitle_search.generation =>
                {
                    self.subtitle_search.searching = false;
                    self.subtitle_search.results = Some(result);
                }
                ServiceEvent::Subtitles { .. } => {}
                ServiceEvent::SubtitleSaved(result) => {
                    self.subtitle_search.downloading = None;
                    match result {
                        Ok(path) => {
                            if let Some(path) = path.to_str() {
                                self.command(&["sub-add", path, "select"], cx);
                            }
                            self.menu = None;
                            self.show_status(tr("Subtitle loaded"));
                        }
                        Err(error) => self.subtitle_search.results = Some(Err(error)),
                    }
                }
                ServiceEvent::Fetch { id, update } => self.fetch_event(id, update, cx),
                ServiceEvent::ToolInstall(update) => self.tool_install_event(update, cx),
                ServiceEvent::ArchiveResolved { identifier, result } => {
                    self.archive_listed(identifier, result)
                }
                ServiceEvent::ResolveCancelled => {
                    self.resolving = false;
                    self.pending_torrent = None;
                }
                // Save to moved this torrent to another machine meanwhile.
                ServiceEvent::Resolved(_) if self.remote_ui.save_to.torrent_machine.is_some() => {}
                ServiceEvent::Resolved(result) => {
                    self.resolving = false;
                    match result {
                        Ok(torrent) => {
                            self.selected_files = torrent
                                .files
                                .iter()
                                .filter(|f| flick_core::library::is_video(&f.relative_path))
                                .map(|f| f.index)
                                .collect();
                            if self.selected_files.is_empty() {
                                self.selected_files
                                    .extend(torrent.files.iter().map(|f| f.index));
                            }
                            self.pending_torrent = Some(torrent);
                        }
                        Err(_) => {
                            if let Some(error) = banner {
                                self.error = Some(error);
                            }
                        }
                    }
                }
                ServiceEvent::ShareChecking(path) => {
                    self.checking_share = Some(path);
                    self.set_page(Page::Downloads);
                }
                ServiceEvent::Shared(result) => {
                    self.checking_share = None;
                    match result {
                        Ok(shared) => {
                            self.remote_ui.save_to.shared_on = None;
                            self.magnet_field
                                .update(cx, |field, cx| field.set_value(shared.magnet.clone(), cx));
                            self.shared_magnet = Some(shared.magnet);
                            self.set_page(Page::Downloads);
                        }
                        Err(_) => {
                            if let Some(error) = banner {
                                self.error = Some(error);
                            }
                        }
                    }
                }
                ServiceEvent::TransferAvailability(availability) => {
                    match &availability {
                        crate::services::TransferAvailability::Checking => {
                            self.transfer_roots = None;
                            self.transfers_known = false;
                            self.posters_dirty = true;
                        }
                        crate::services::TransferAvailability::Ready => {
                            self.posters_dirty = true;
                        }
                        // The Downloads page and the notices say why, from
                        // `transfer_availability`; a retry that ended here
                        // is settled.
                        crate::services::TransferAvailability::Unavailable {
                            roots,
                            roots_complete,
                            ..
                        } => {
                            self.transfers_known = false;
                            self.transfer_roots = roots_complete.then(|| roots.clone());
                            self.library_ui_state.transfers_retry = None;
                            self.posters_dirty = true;
                        }
                    }
                    self.transfer_availability = availability;
                    self.local_downloads(false, cx);
                }
                ServiceEvent::TransferRoots(roots) => {
                    self.transfer_roots = Some(roots);
                    self.posters_dirty = true;
                }
                ServiceEvent::Progress(downloads) => {
                    let mut verified = false;
                    for download in &downloads {
                        if matches!(
                            download.state,
                            flick_torrent::TransferState::Checking
                                | flick_torrent::TransferState::Error
                        ) {
                            continue;
                        }
                        for file in &download.files {
                            if file.selected && file.verified_bytes == file.length {
                                verified |= self.store.data.clear_verified_torrent_file(
                                    &file.path,
                                    &download.infohash,
                                    file.index,
                                );
                            }
                        }
                    }
                    self.downloads = downloads;
                    let was_known = std::mem::replace(&mut self.transfers_known, true);
                    if !was_known {
                        self.posters_dirty = true;
                        // Transfers are back: a retry has settled.
                        self.library_ui_state.transfers_retry = None;
                        self.local_downloads(false, cx);
                    }
                    self.transfers_changed(cx);
                    if verified && let Err(error) = self.store.queue_save() {
                        self.error = Some(trf("Could not save verification state: {0}", &[&error]));
                    }
                }
                ServiceEvent::DownloadAccepted { infohash, selected } => {
                    // New admission invalidates any old verified snapshot. Never
                    // let a partial re-download inherit a previous owner's proof.
                    self.downloads
                        .retain(|download| download.infohash != infohash);
                    for (path, index) in &selected {
                        self.store
                            .data
                            .allow_torrent_restore(path, &infohash, *index);
                        self.store
                            .data
                            .quarantine_torrent_file(path, &infohash, *index);
                    }
                    self.library_files_restored(selected.iter().map(|(path, _)| path));
                    self.transfers_changed(cx);
                    self.library_changed(cx);
                    if let Err(error) = self.store.queue_save() {
                        self.error = Some(trf("Could not save download state: {0}", &[&error]));
                    }
                }
                ServiceEvent::TorrentCompleted {
                    infohash,
                    file_index,
                    path,
                } => {
                    // Completion is admitted by the service only after selected,
                    // full verification of this exact engine destination.
                    self.store
                        .data
                        .clear_verified_torrent_file(&path, &infohash, file_index);
                    if !self.store.data.is_torrent_removed(&infohash, file_index) {
                        self.store.data.bind_torrent(&path, &infohash, file_index);
                    }
                    self.transfers_changed(cx);
                    self.library_changed(cx);
                    if let Err(error) = self.store.queue_save() {
                        self.error = Some(trf("Could not save the library: {0}", &[&error]));
                    }
                }
                ServiceEvent::Completed(path) => {
                    // The identified Fetch event decides whether this explicit
                    // admission predates any subsequent library removal.
                    self.store.data.add_video(&path);
                    self.library_changed(cx);
                    if let Err(error) = self.store.queue_save() {
                        self.error = Some(trf("Could not save the library: {0}", &[&error]));
                    }
                }
                ServiceEvent::Error(_) => {
                    self.resolving = false;
                    if let Some(error) = banner {
                        self.error = Some(error);
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn pick_library(
        &mut self,
        folder: bool,
        share: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !folder || share,
            directories: folder,
            multiple: !folder && !share,
            prompt: Some(
                if share {
                    tr("Share files or a folder")
                } else if folder {
                    tr("Add a media folder")
                } else {
                    tr("Add files to library")
                }
                .into(),
            ),
        });
        let cache = super::thumbnail_cache();
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            match result {
                Ok(Ok(Some(paths))) if !share && !folder && paths.len() == 1
                    && super::playlist_ui::is_playlist(&paths[0]) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.open(paths[0].clone(), player_ui::Origin::Pointer, window, cx);
                    });
                }
                Ok(Ok(Some(paths))) if !share && !folder => {
                    let (torrents, videos): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| {
                        path.extension().is_some_and(|v| v.eq_ignore_ascii_case("torrent"))
                    });
                    // Only torrents is no video import, as when they're dropped:
                    // it leaves the last import's result alone.
                    let importing = !videos.is_empty();
                    if importing {
                        let _ = this.update_in(cx, |this, _, cx| this.begin_import(None, cx));
                    }
                    let (media, errors) = cx.background_executor()
                        .spawn(async move {
                            let (paths, errors) = validate_library_files(videos);
                            (crate::music::MediaImport::read(paths, cache.as_deref()), errors)
                        }).await;
                    let _ = this.update_in(cx, |this, _, cx| {
                        let counts = (media.len(), errors.len(), torrents.len());
                        let added = this.add_imported(media, cx);
                        this.resolve_imported_torrents(torrents, errors, cx);
                        this.persist();
                        let (found, errors, torrents) = counts;
                        if importing {
                            this.finish_import(ImportOutcome::of(found, added, None, errors, torrents), cx);
                        }
                    });
                }
                result => {
                    let _ = this.update_in(cx, |this, window, cx| match result {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                if share { this.show_page(Page::Downloads, window, cx); this.send(ServiceCommand::Share(path), cx); }
                                else { this.import_folder(path, window, cx); }
                            }
                        }
                        Ok(Ok(None)) => {}
                        _ => { this.error = Some(tr("The file picker could not open. You can also drop files into the library.").into()); cx.notify(); }
                    });
                }
            }
        }).detach();
    }

    pub(super) fn import_folder(&mut self, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        let folder = folder_label(&path);
        self.begin_import(Some(folder.clone()), cx);
        let cache = super::thumbnail_cache();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::music::scan_media(&path)
                        .map(|paths| crate::music::MediaImport::read(paths, cache.as_deref()))
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                let outcome = match result {
                    Ok(paths) => {
                        let found = paths.len();
                        let added = this.add_imported(paths, cx);
                        this.persist();
                        ImportOutcome::of(found, added, Some(folder), 0, 0)
                    }
                    Err(error) => {
                        this.error = Some(trf(
                            "Could not add {0}: {1}",
                            &[&folder, &format_args!("{:#}", error)],
                        ));
                        ImportOutcome::Quiet
                    }
                };
                this.finish_import(outcome, cx);
            });
        })
        .detach();
    }

    fn export_torrent(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        let receiver =
            cx.prompt_for_new_path(&self.download_folder, Some(&format!("{id}.torrent")));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, _, cx| match result {
                Ok(Ok(Some(path))) => this.send(ServiceCommand::Export { id, path }, cx),
                Ok(Ok(None)) => {}
                _ => {
                    this.error = Some(tr("The save picker could not open.").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn update_transfer_preferences(&mut self, cx: &mut Context<Self>) {
        let preferences = &self.store.data.transfers;
        let command = ServiceCommand::ConfigureTransfers {
            seed_completed: preferences.seed_completed.unwrap_or(false),
            download_bps: preferences.download_bps,
            upload_bps: preferences.upload_bps,
        };
        if let Err(error) = self.store.queue_save() {
            self.error = Some(trf("Could not save transfer preferences: {0}", &[&error]));
        }
        self.send(command, cx);
    }

    pub(super) fn seeding_choice(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        if self.store.data.transfers.seed_completed.is_some() {
            return div();
        }
        v_flex().gap_2().my_3()
            .child(div().child(tr("Keep sharing completed downloads?")))
            .child(div().text_size(t.font(12.)).text_color(t.muted)
                .child(tr("Sharing uploads to other peers while Flick is open. Until you choose, completed downloads pause. Files you explicitly share keep sharing.")))
            .child(h_flex().gap_2()
                .child(self.button("seed-choice-on", None, tr("Keep Sharing"), false, cx, |this, _, cx| {
                    this.store.data.transfers.seed_completed = Some(true); this.update_transfer_preferences(cx);
                }))
                .child(self.button("seed-choice-off", None, tr("Pause When Complete"), false, cx, |this, _, cx| {
                    this.store.data.transfers.seed_completed = Some(false); this.update_transfer_preferences(cx);
                })))
    }

    pub(super) fn choose_download_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("Download to folder").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.folder_field.update(cx, |field, cx| {
                        field.set_value(path.to_string_lossy().into_owned(), cx)
                    });
                    this.download_folder = path;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn page_actions(&self) -> Vec<(&'static str, &'static str, Control)> {
        match self.page {
            Page::Home | Page::Videos | Page::Shows | Page::Music => vec![
                ("folder-plus", tr("Add Folder…"), Control::AddFolder),
                ("plus", tr("Add Files…"), Control::AddVideos),
            ],
            Page::Downloads => vec![
                ("magnet", tr("Paste Link"), Control::PasteMagnet),
                ("share-2", tr("Share Files…"), Control::Share),
            ],
            Page::History | Page::Network | Page::Settings | Page::Shortcuts | Page::Messages => {
                Vec::new()
            }
        }
    }

    /// The current page's actions as macOS 27 toolbar items on one glass
    /// capsule, or `None` when the page has none.
    fn glass_actions(&self, cx: &Context<Self>) -> Option<Div> {
        let actions = self.page_actions();
        if actions.is_empty() {
            return None;
        }
        let labels = self.store.data.appearance.show_labels;
        let mut group = glass_group(cx.theme());
        for (index, (name, label, control)) in actions.iter().copied().enumerate() {
            group = group.child(self.glass_item(
                ("page-action", index),
                name,
                label,
                labels,
                cx,
                move |this, w, cx| this.handle(control, w, cx),
            ));
        }
        Some(group)
    }

    /// Icon buttons for the current page, used in GNOME header bars and
    /// Linear's header.
    /// With "Show button labels" on, they become text buttons.
    fn action_icons(&self, cx: &Context<Self>) -> Div {
        let labels = self.store.data.appearance.show_labels;
        let mut actions = h_flex().gap_1();
        for (index, (name, label, control)) in self.page_actions().iter().copied().enumerate() {
            let id = ("page-action", index);
            let on_click = move |this: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                this.handle(control, w, cx)
            };
            actions = actions.child(if labels {
                self.button(id, Some(name), label, false, cx, on_click)
            } else {
                self.icon_button(id, name, label, cx, on_click)
            });
        }
        actions
    }

    pub(super) fn library_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let title = self.page_heading(cx);
        let body = A11y::new(
            "library-content",
            if self.page == Page::Settings {
                A11yRole::Group
            } else {
                A11yRole::List
            },
            title,
        )
        .scope(self.page_body(window, cx));
        let controls = self.window_controls(window, false, cx);
        match t.style {
            // macOS 27: an edge-to-edge sidebar beside a uniform toolbar,
            // whose items sit on glass capsules 6 pt apart and 8 pt from the
            // window edge. As in Raycast's navigation bar, the title sits
            // 16 px in, in its 600 weight, above a hairline. The page also
            // fades out under the toolbar once it scrolls (`scroll_edge`).
            // The page and toolbar are opaque; only the sidebar may show the
            // desktop through it.
            Style::Mac => {
                let toolbar = div()
                    .id("toolbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .pl(px(16.))
                    .pr(px(8.))
                    .gap(px(6.))
                    .bg(t.chrome)
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_size(t.font(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .children(self.glass_actions(cx))
                    .child(
                        self.search_field(window, cx)
                            .flex_shrink()
                            .w(t.font(250.))
                            .min_w(px(140.)),
                    );
                h_flex()
                    .size_full()
                    .items_start()
                    .child(self.sidebar(controls, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .bg(t.window)
                            .child(
                                A11y::new("library-toolbar", A11yRole::Group, title)
                                    .scope(self.titlebar_area(toolbar, cx)),
                            )
                            .child(body),
                    )
                    .into_any_element()
            }
            Style::Windows => {
                let titlebar = div()
                    .id("titlebar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .pl(px(14. + self.traffic_light_space()))
                    .gap_3()
                    .child(app_icon(16.))
                    .child(div().flex_none().text_size(t.font(12.)).child("Flick"))
                    .child(div().flex_1())
                    .child(self.search_field(window, cx).w(t.font(380.)).flex_shrink())
                    .child(div().flex_1())
                    .when_some(controls, |d, c| d.child(c));
                v_flex()
                    .size_full()
                    .bg(t.chrome)
                    .child(self.titlebar_area(titlebar, cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h(px(0.))
                            .child(self.sidebar(None, cx))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .bg(t.window)
                                    .rounded_tl(px(8.))
                                    .border_t_1()
                                    .border_l_1()
                                    .border_color(t.border)
                                    .child(body),
                            ),
                    )
                    .into_any_element()
            }
            Style::Gnome => {
                let settings_mode = self.settings_mode();
                let searchable =
                    settings_mode || matches!(self.page, Page::Home | Page::Videos | Page::Music);
                let typed = if settings_mode {
                    !self.settings_search.read(cx).value().is_empty()
                } else {
                    !self.query.is_empty()
                };
                let search_visible = searchable && (self.search_open || typed);
                let header = div()
                    .id("headerbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .relative()
                    .h(px(t.titlebar_height))
                    .px_1p5()
                    .gap_1()
                    .child(self.action_icons(cx))
                    .child(
                        div()
                            .absolute()
                            .left(px(140.))
                            .right(px(140.))
                            .text_center()
                            .font_weight(FontWeight::BOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(title),
                    )
                    .child(div().flex_1())
                    .when(searchable, |d| {
                        d.child(self.icon_toggle(
                            "toggle-search",
                            "search",
                            tr("Search"),
                            search_visible,
                            cx,
                            |this, w, cx| {
                                if this.search_open {
                                    this.search_open = false;
                                    this.focus.focus(w);
                                    cx.notify();
                                } else {
                                    this.focus_search(w, cx);
                                }
                            },
                        ))
                    })
                    .when_some(controls, |d, c| d.child(c));
                div()
                    .flex()
                    .size_full()
                    .bg(t.window)
                    .child(self.sidebar(None, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .child(self.titlebar_area(header, cx))
                            .when(search_visible, |d| {
                                d.child(h_flex().flex_none().justify_center().px_4().pb_2().child(
                                    self.search_field(window, cx).w(t.font(420.)).flex_shrink(),
                                ))
                            })
                            .child(body),
                    )
                    .into_any_element()
            }
            // Cloudflare's dashboard: a full-height Kumo sidebar, then a
            // breadcrumb bar with search over the page.
            Style::Cloudflare => {
                let topbar = div()
                    .id("toolbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .px_6()
                    .gap_3()
                    .border_b_1()
                    .border_color(t.border)
                    .child(self.breadcrumbs(&t, cx))
                    .child(div().flex_1())
                    .child(self.search_field(window, cx).w(t.font(280.)).flex_shrink())
                    .when_some(controls, |d, c| d.child(c));
                h_flex()
                    .size_full()
                    .items_start()
                    .bg(t.window)
                    .child(self.sidebar(None, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .child(self.titlebar_area(topbar, cx))
                            .child(body),
                    )
                    .into_any_element()
            }
            // Vercel's dashboard: a background-100 sidebar and header, with
            // pages on background-200.
            Style::Vercel => {
                let topbar = div()
                    .id("toolbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .px_4()
                    .gap_3()
                    .bg(t.chrome)
                    .border_b_1()
                    .border_color(t.border)
                    .child(self.breadcrumbs(&t, cx))
                    .child(div().flex_1())
                    .child(self.search_field(window, cx).w(t.font(260.)).flex_shrink())
                    .when_some(controls, |d, c| d.child(c));
                h_flex()
                    .size_full()
                    .items_start()
                    .bg(t.window)
                    .child(self.sidebar(None, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .child(self.titlebar_area(topbar, cx))
                            .child(body),
                    )
                    .into_any_element()
            }
            // Linear: the sidebar sits on the window background and the page
            // is a bordered, rounded panel inset from the window edges.
            Style::Linear => {
                let header = div()
                    .id("toolbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .pl_4()
                    .pr_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.border)
                    .child(self.breadcrumbs(&t, cx))
                    .child(div().flex_1())
                    .child(self.action_icons(cx))
                    .child(self.search_field(window, cx).w(t.font(220.)).flex_shrink())
                    .when_some(controls, |d, c| d.child(c));
                h_flex()
                    .size_full()
                    .items_start()
                    .bg(t.chrome)
                    .child(self.sidebar(None, cx))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .py_2()
                            .pr_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(t.border)
                                    .bg(t.window)
                                    .shadow_xs()
                                    .overflow_hidden()
                                    .child(self.titlebar_area(header, cx))
                                    .child(body),
                            ),
                    )
                    .into_any_element()
            }
            // PostHog: the navigation bar, then a scene header holding the
            // breadcrumbs over the scene.
            Style::PostHog => {
                let header = div()
                    .id("toolbar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .px_4()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.border)
                    .child(self.breadcrumbs(&t, cx))
                    .child(div().flex_1())
                    .child(self.search_field(window, cx).w(t.font(240.)).flex_shrink())
                    .when_some(controls, |d, c| d.child(c));
                h_flex()
                    .size_full()
                    .items_start()
                    .bg(t.window)
                    .child(self.sidebar(None, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .child(self.titlebar_area(header, cx))
                            .child(body),
                    )
                    .into_any_element()
            }
        }
    }

    /// The page's place in the app: Kumo's Breadcrumbs, Vercel's slashes,
    /// Linear's header title, or PostHog's scene trail.
    fn breadcrumbs(&self, t: &Theme, cx: &App) -> Div {
        let page = t.case(self.page_heading(cx));
        let (separator, size) = match t.style {
            Style::Vercel => ("/", 14.),
            Style::Linear => ("›", 13.),
            Style::PostHog => ("/", 13.),
            _ => ("›", 14.),
        };
        let crumb = |text: &'static str| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(t.muted)
                .child(text)
        };
        h_flex()
            .min_w(px(0.))
            .gap_2()
            .text_size(t.font(size))
            .child(crumb("Flick"))
            .child(
                div()
                    .flex_none()
                    .text_color(if t.style == Style::Vercel {
                        Rgba { a: 0.35, ..t.text }
                    } else {
                        t.muted
                    })
                    .child(separator),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .child(page),
            )
    }

    fn sidebar(&self, controls: Option<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let (fill, ink) = t.sidebar_look(
            self.backdrop.unwrap_or(Backdrop::Opaque),
            self.window_active,
        );
        let active = self
            .downloads
            .iter()
            .filter(|d| {
                matches!(
                    d.state,
                    flick_torrent::TransferState::Downloading
                        | flick_torrent::TransferState::Checking
                )
            })
            .count()
            + self.fetches.active();
        let badge = (active > 0).then(|| active.to_string());
        let item = |page: Page, name: &'static str, badge: Option<String>| {
            self.nav_item(page, name, badge, cx).into_any_element()
        };
        // In Settings, its categories take the place of the library, with
        // the way back at the top.
        let settings_mode = self.settings_mode();
        let (library, transfers, settings) = if settings_mode {
            (self.settings_nav(cx), None, None)
        } else {
            (
                vec![
                    item(Page::Home, "house", None),
                    item(Page::Videos, "film", None),
                    item(Page::Shows, "library", None),
                    item(Page::Music, "audio-lines", None),
                    item(Page::History, "history", None),
                    item(Page::Network, "share-2", None),
                ],
                Some(item(Page::Downloads, "download", badge)),
                Some(
                    v_flex()
                        .gap_0p5()
                        .child(item(Page::Settings, "palette", None)),
                ),
            )
        };
        let heading = |text: &'static str| {
            div()
                // macOS 27 sets headings 16 pt from the sidebar's edge.
                .px(px(if t.style == Style::Mac { 6. } else { 10. }))
                .pt_4()
                .pb_1()
                .text_size(t.font(11.))
                // Raycast's small labels are medium weight.
                .font_weight(if t.style == Style::Mac {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if t.style == Style::Mac {
                    ink.muted
                } else {
                    t.muted
                })
                .child(text)
        };
        let sidebar = match t.style {
            // macOS 27's sidebar runs edge to edge, with no float, border,
            // or shadow. Rows sit 10 pt in, under the traffic lights. Over
            // the glass its fill is the sidebar material's translucent
            // tint, so the blurred desktop shows through, as in Finder. A
            // hairline ends it, as Raycast's sidebar ends.
            Style::Mac => {
                let header = div()
                    .id("sidebar-titlebar")
                    .flex()
                    .items_center()
                    .h(px(40.))
                    .pl(px(9.))
                    .flex_none()
                    .when_some(controls, |d, c| d.child(c));
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .px(px(10.))
                    .pb(px(10.))
                    .bg(fill)
                    .border_r_1()
                    .border_color(t.border)
                    .text_color(ink.text)
                    .child(self.titlebar_area(header, cx))
                    // In Settings the way back sits a little below the
                    // traffic lights, where the Library heading would be.
                    .when(settings_mode, |d| d.child(div().h(px(8.))))
                    .when(!settings_mode, |d| d.child(heading(tr("Library"))))
                    .children(library)
                    .when_some(transfers, |d, transfers| {
                        d.child(heading(tr("Transfers"))).child(transfers)
                    })
                    .child(div().flex_1())
                    .children(settings)
            }
            Style::Windows => v_flex()
                .flex_none()
                .w(px(t.sidebar_width))
                .h_full()
                .px_1()
                .pt_1()
                .pb_1()
                .gap_0p5()
                .children(library)
                .children(transfers)
                .child(div().flex_1())
                .children(settings),
            Style::Gnome => {
                let header = div()
                    .id("sidebar-headerbar")
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .h(px(t.titlebar_height))
                    .pl(px(self.traffic_light_space()))
                    .font_weight(FontWeight::BOLD)
                    .child("Flick");
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .bg(t.sidebar)
                    .border_r_1()
                    .border_color(t.border)
                    .child(self.titlebar_area(header, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .px_1p5()
                            .pb_1p5()
                            .gap_0p5()
                            .children(library)
                            .when_some(transfers, |d, transfers| {
                                d.child(div().my_1p5().mx_2().h(px(1.)).bg(t.border))
                                    .child(transfers)
                            })
                            .child(div().flex_1())
                            .children(settings),
                    )
            }
            // Kumo's Sidebar: a 58 px header over a border, labeled groups,
            // and a footer above a border.
            Style::Cloudflare => {
                let header = div()
                    .id("sidebar-titlebar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap_2()
                    .h(px(58.))
                    .pl(px(16. + self.traffic_light_space()))
                    .pr_4()
                    .border_b_1()
                    .border_color(t.border)
                    .child(app_icon(22.))
                    .child(
                        div()
                            .text_size(t.font(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Flick"),
                    );
                let label = |text: &'static str, first: bool| {
                    div()
                        .when(!first, |d| d.mt_4())
                        .mb_2()
                        .px_3()
                        .text_size(t.font(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.muted)
                        .child(text)
                };
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .bg(t.sidebar)
                    .border_r_1()
                    .border_color(t.border)
                    .child(self.titlebar_area(header, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .px_2()
                            .py_3()
                            .gap(px(1.))
                            .when(!settings_mode, |d| d.child(label(tr("Library"), true)))
                            .children(library)
                            .when_some(transfers, |d, transfers| {
                                d.child(label(tr("Transfers"), false)).child(transfers)
                            }),
                    )
                    .when_some(settings, |d, settings| {
                        d.child(
                            v_flex()
                                .flex_none()
                                .px_2()
                                .py_2()
                                .gap(px(1.))
                                .border_t_1()
                                .border_color(t.border)
                                .child(settings),
                        )
                    })
            }
            // Vercel: the app's name where the dashboard puts its team, then
            // the page links, with Settings at the foot. There is nothing to
            // switch to, so it has no switcher chevron, and design.md rules
            // out a pill for plain metadata.
            Style::Vercel => {
                let header = div()
                    .id("sidebar-titlebar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap_2()
                    .h(px(t.titlebar_height))
                    .pl(px(16. + self.traffic_light_space()))
                    .pr_3()
                    .border_b_1()
                    .border_color(t.border)
                    .child(app_icon(20.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child("Flick"),
                    );
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .bg(t.sidebar)
                    .border_r_1()
                    .border_color(t.border)
                    .child(self.titlebar_area(header, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .px_2()
                            .py_2()
                            .gap(px(2.))
                            .children(library)
                            .when_some(transfers, |d, transfers| {
                                d.child(div().my_2().mx_2().h(px(1.)).bg(t.border))
                                    .child(transfers)
                            }),
                    )
                    .when_some(settings, |d, settings| {
                        d.child(
                            v_flex()
                                .flex_none()
                                .px_2()
                                .pb_2()
                                .gap(px(2.))
                                .child(settings),
                        )
                    })
            }
            // Linear: a workspace switcher over the links, sections with
            // small headings, and no background of its own.
            Style::Linear => {
                let top = div()
                    .id("sidebar-titlebar")
                    .flex()
                    .items_center()
                    .flex_none()
                    .h(px(if cfg!(target_os = "macos") { 44. } else { 8. }))
                    .pl(px(self.traffic_light_space()));
                let workspace = h_flex()
                    .flex_none()
                    .gap_2()
                    .h(px(32.))
                    .px_2()
                    .rounded(px(6.))
                    .child(app_icon(18.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Flick"))
                    .child(icon("chevron-down", 12., t.muted));
                let heading = |text: &'static str| {
                    h_flex()
                        .mt_3()
                        .h(px(28.))
                        .px_2()
                        .gap_1()
                        .text_size(t.font(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.muted)
                        .child(text)
                        .child(icon("chevron-down", 10., t.muted))
                };
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .px_2()
                    .pb_2()
                    .child(self.titlebar_area(top, cx))
                    .child(workspace)
                    .child(
                        v_flex()
                            .flex_1()
                            .mt_2()
                            .gap(px(1.))
                            .children(library)
                            .when_some(transfers, |d, transfers| {
                                d.child(heading(tr("Transfers"))).child(transfers)
                            }),
                    )
                    .children(settings)
            }
            // PostHog's navigation bar: a project switcher on a highlight,
            // then links, a divider, and the footer.
            Style::PostHog => {
                let top = div()
                    .id("sidebar-titlebar")
                    .flex_none()
                    .h(px(if cfg!(target_os = "macos") { 38. } else { 4. }));
                let project = h_flex()
                    .flex_none()
                    .mx_1()
                    .mt_1()
                    .gap_1p5()
                    .p_1()
                    .rounded(px(8.))
                    .bg(t.inset)
                    .child(app_icon(20.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Flick"),
                    )
                    .child(icon("chevron-down", 14., t.muted));
                v_flex()
                    .flex_none()
                    .w(px(t.sidebar_width))
                    .h_full()
                    .bg(t.sidebar)
                    .border_r_1()
                    .border_color(t.border)
                    .child(self.titlebar_area(top, cx))
                    .child(project)
                    .child(
                        v_flex()
                            .flex_1()
                            .px_1()
                            .pt_2()
                            .gap(px(1.))
                            .children(library)
                            .when_some(transfers, |d, transfers| {
                                d.child(div().my_1().h(px(1.)).bg(t.border))
                                    .child(transfers)
                            }),
                    )
                    .when_some(settings, |d, settings| {
                        d.child(
                            v_flex()
                                .flex_none()
                                .px_1()
                                .pb_2()
                                .gap(px(1.))
                                .child(settings),
                        )
                    })
            }
        };
        let name = if settings_mode {
            tr("Settings")
        } else {
            tr("Library")
        };
        A11y::new("sidebar", A11yRole::Group, name).scope(sidebar)
    }

    fn nav_item(
        &self,
        page: Page,
        name: &'static str,
        badge: Option<String>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let on = self.view == View::Library && self.page == page;
        let id = ElementId::from(SharedString::from(format!("nav-{}", page.title())));
        self.nav_row(
            id,
            page.title(),
            name,
            badge,
            Some(on),
            cx,
            move |this, window, cx| this.show_page(page, window, cx),
        )
    }

    /// A sidebar row: an icon, a label, and an optional count. A page's row
    /// is a tab, `selected` and highlighted while it shows; an action's row,
    /// with no `selected`, is a button.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn nav_row(
        &self,
        id: ElementId,
        label: &'static str,
        name: &'static str,
        badge: Option<String>,
        selected: Option<bool>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let on = selected == Some(true);
        let a11y = match selected {
            Some(on) => A11y::new(id.clone(), A11yRole::Tab, label).selected(on),
            None => A11y::new(id.clone(), A11yRole::Button, label),
        };
        let (height, radius, gap, icon_size) = t.spec.nav;
        let (_, ink) = t.sidebar_look(
            self.backdrop.unwrap_or(Backdrop::Opaque),
            self.window_active,
        );
        // Label and icon colors. The company dashboards draw links in a
        // secondary gray and the current page in the text color.
        let (label_color, icon_color, pad) = match t.style {
            Style::Mac => (None, ink.icon, 10.),
            Style::Windows | Style::Gnome => (None, t.text, 10.),
            Style::Cloudflare => (None, if on { t.text } else { t.muted }, 12.),
            Style::Vercel | Style::PostHog => (
                Some(if on { t.text } else { t.muted }),
                if on { t.text } else { t.muted },
                if t.style == Style::Vercel { 8. } else { 6. },
            ),
            Style::Linear => (None, t.muted, 8.),
        };
        let label_size = match t.style {
            Style::Cloudflare | Style::Linear => Some(13.),
            _ => None,
        };
        let hover = if t.style == Style::Vercel {
            t.control_hover
        } else {
            t.row_hover()
        };
        let el = h_flex()
            .id(id.clone())
            .relative()
            .flex_none()
            .h(px(height))
            .px(px(pad))
            .gap(px(gap))
            .rounded(px(radius))
            .cursor_pointer()
            .when(on, |d| d.bg(t.selection))
            .when(!on, |d| d.hover(move |s| s.bg(hover)))
            // macOS 27 and GNOME bolden the current page.
            .when(on && matches!(t.style, Style::Gnome | Style::Mac), |d| {
                d.font_weight(FontWeight::SEMIBOLD)
            })
            .when(t.style.is_company(), |d| d.font_weight(FontWeight::MEDIUM))
            .when_some(label_color, |d, color| d.text_color(color))
            .when_some(label_size, |d, size| d.text_size(t.font(size)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                a11y.help(badge.as_deref().unwrap_or_default())
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _: &ClickEvent, window, cx| on_click(this, window, cx)),
            )
            .when(on && t.style == Style::Windows, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(10.))
                        .w(px(3.))
                        .h(px(16.))
                        .rounded_full()
                        .bg(t.accent),
                )
            })
            .child(icon(name, icon_size, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(t.case(label)),
            )
            .when_some(badge, |d, badge| {
                let pill = div()
                    .px_1p5()
                    .rounded_full()
                    .text_size(t.font(11.))
                    .child(badge);
                d.child(match t.style {
                    Style::Mac => pill.text_color(ink.muted),
                    Style::Linear => pill.text_color(t.muted),
                    // Kumo's sidebar badge: a dashed outline.
                    Style::Cloudflare => pill
                        .py_0p5()
                        .border_1()
                        .border_dashed()
                        .border_color(t.border)
                        .font_weight(FontWeight::MEDIUM),
                    Style::Vercel => pill
                        .bg(t.inset)
                        .text_color(t.text)
                        .font_weight(FontWeight::MEDIUM),
                    _ => pill.bg(t.accent).text_color(t.on_accent),
                })
            });
        self.focusable(el, &id, None, radius, (0., 0.), cx)
    }

    /// Search results live in the search menu, so typing never replaces
    /// the welcome screen. An import into the empty library keeps it up and
    /// reports in its drop area until videos arrive.
    fn first_run(&self) -> bool {
        self.store.data.library.is_empty()
            && self.store.data.music.is_empty()
            && self.store.data.recent.is_empty()
            && !self.resolving
            && self.pending_torrent.is_none()
            && self.pending_open.is_none()
            && self.store.data.remote.servers.is_empty()
    }

    /// Width available to page content, used to size card grids.
    fn content_width(&self, window: &Window, cx: &Context<Self>) -> f32 {
        let t = cx.theme();
        // Borders and margins beside the page, plus its padding on both sides.
        let chrome = match t.style {
            Style::Mac => 40.,
            Style::Windows => 1. + 64.,
            Style::Gnome => 1. + 56.,
            Style::Cloudflare | Style::Vercel => 1. + 64.,
            Style::Linear => 10. + 48.,
            Style::PostHog => 1. + 48.,
        };
        let frame = if matches!(
            window.window_decorations(),
            gpui::Decorations::Client { .. }
        ) {
            20.
        } else {
            0.
        };
        (f32::from(window.viewport_size().width) - t.sidebar_width - chrome - frame - 12.).max(240.)
    }

    /// "Flick X is available", with Download, What's New, and a close button
    /// that hides it until a later version.
    fn update_notice(&self, t: &Theme, cx: &Context<Self>) -> Option<Div> {
        let update = self.announced_update()?.clone();
        let text = trf(
            "Flick {0} is available. You have {1}.",
            &[&update.version, &env!("CARGO_PKG_VERSION")],
        );
        let mut announcement = notice(t, false, text).mb_4();
        if let Some(file) = update.download {
            announcement = announcement.child(self.button(
                "update-download",
                Some("download"),
                tr("Download"),
                true,
                cx,
                move |_, _, cx| cx.open_url(&file),
            ));
        }
        let page = update.page;
        Some(
            announcement
                .child(self.button(
                    "update-notes",
                    None,
                    tr("What's New"),
                    false,
                    cx,
                    move |_, _, cx| cx.open_url(&page),
                ))
                .child(self.icon_button(
                    "update-dismiss",
                    "x",
                    tr("Hide until the next version"),
                    cx,
                    |this, _, cx| this.dismiss_update(cx),
                )),
        )
    }

    fn page_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.library_ui_state.begin_visible_posters();
        if self.library_ui_state.posters.is_none() {
            self.library_ui_state.posters = Some(cx.new(PosterCache::new));
        }
        let t = cx.theme().clone();
        // Lasting notices fade in from when they appeared, so switching
        // pages or remounting them never replays it. Their height isn't
        // animated.
        let now = Instant::now();
        let overlays = &self.overlays;
        if [
            &overlays.error,
            &overlays.update_notice,
            &overlays.transfers_notice,
        ]
        .iter()
        .any(|notice| notice.fading(crate::motion::NOTICE_IN, now))
        {
            window.request_animation_frame();
        }
        let error_opacity = overlays.error.opacity(crate::motion::NOTICE_IN, now);
        let update_opacity = overlays
            .update_notice
            .opacity(crate::motion::NOTICE_IN, now);
        let transfers_opacity = overlays
            .transfers_notice
            .opacity(crate::motion::NOTICE_IN, now);
        // Its words scroll past a few lines, so long details (many files
        // that couldn't be added) never push the page or Dismiss away.
        let error = self.error.clone().map(|error| {
            capped_notice(
                &t,
                true,
                "error-details",
                &self.overlays.error_details.handle,
                error,
                t.font(ERROR_DETAILS_MAX),
            )
            .opacity(error_opacity)
            .child(self.icon_button(
                "dismiss-error",
                "x",
                tr("Dismiss"),
                cx,
                |this, w, cx| this.handle(Control::DismissError, w, cx),
            ))
        });
        let announcement = self
            .update_notice(&t, cx)
            .map(|notice| notice.opacity(update_opacity));
        // Why downloads are unavailable, from the one state that knows.
        // Downloads says so where its transfers would be.
        let downloads_notice = match self.local_transfers() {
            DownloadsEmpty::Unavailable { message, retrying } if self.page != Page::Downloads => {
                Some(
                    notice(&t, true, unavailable_notice(&message))
                        .mb_4()
                        .opacity(transfers_opacity)
                        .child(self.retry_transfers_button(
                            "retry-downloads",
                            tr("Retry downloads"),
                            retrying,
                            cx,
                        )),
                )
            }
            _ => None,
        };
        // The import's notice, except on a page that draws the import in
        // its own empty state, the welcome screen included. Worked out
        // before the welcome screen returns, so it also notes the notice
        // is down there and doesn't come back over the videos it adds.
        let welcome = self.page == Page::Home && self.first_run();
        let import_notice = import_notice_frame(
            self.import_shown(cx),
            welcome || self.page_draws_import(),
            &self.library_ui_state.import_notice_up,
        );
        if welcome {
            return v_flex()
                .flex_1()
                .min_h(px(0.))
                .items_center()
                .justify_center()
                .px_8()
                .children(error.map(|error| error.mb_4()))
                .children(downloads_notice)
                .children(announcement)
                .child(self.welcome(cx))
                .into_any_element();
        }
        let (x, top) = match t.style {
            // Aligned with the toolbar title.
            Style::Mac => (20., 16.),
            Style::Windows => (32., 22.),
            Style::Gnome => (28., 10.),
            Style::Cloudflare => (32., 28.),
            Style::Vercel => (32., 32.),
            Style::Linear => (24., 24.),
            Style::PostHog => (24., 20.),
        };
        let width = self.content_width(window, cx);
        let virtual_page = matches!(
            self.page,
            Page::Videos | Page::History | Page::Shows | Page::Network | Page::Music
        );
        let mut body = v_flex()
            .id("page-scroll")
            .flex_1()
            .min_h(px(0.))
            .when(!virtual_page, |d| d.overflow_y_scroll())
            .when(virtual_page, |d| d.overflow_hidden())
            .px(px(x))
            .pt(px(top))
            .pb_8();
        if !virtual_page {
            body =
                self.with_scroll_keys(body, "page-scroll", &self.library_ui_state.page_scroll, cx);
        }
        if t.spec.page_title > 0. {
            body = body.child(self.page_header(cx));
        }
        let import_notice = import_notice.map(|(text, choose)| {
            notice(&t, false, text).mb_4().when(choose, |d| {
                d.child(self.button(
                    "notice-choose-folder",
                    Some("folder-open"),
                    tr("Choose Another Folder…"),
                    false,
                    cx,
                    |this, w, cx| this.handle(Control::AddFolder, w, cx),
                ))
                // It also goes when the page changes; Dismiss lets it go here.
                .child(self.icon_button(
                    "dismiss-nothing-found",
                    "x",
                    tr("Dismiss"),
                    cx,
                    |this, _, cx| {
                        this.import.left_page();
                        cx.notify();
                    },
                ))
            })
        });
        // An error stays in view above the page, wherever it is scrolled,
        // and a new one replaces the last with a fresh fade.
        let pinned_error = error.map(|error| {
            div()
                .flex_none()
                .w_full()
                .px(px(x))
                .pt(px(top))
                .child(error)
        });
        let pin = move |body: AnyElement| match pinned_error {
            Some(error) => v_flex()
                .flex_1()
                .min_h(px(0.))
                .child(error)
                .child(body)
                .into_any_element(),
            None => body,
        };
        let has_notices = self.announced_update().is_some()
            || import_notice.is_some()
            || self.resolving
            || self.pending_open.is_some()
            || downloads_notice.is_some();
        let mut notices = v_flex().w_full().children(import_notice);
        if self.resolving {
            notices = notices.child(notice(&t, false, tr("Finding peers…")).mb_4().child(
                self.button(
                    "cancel-resolve",
                    None,
                    tr("Cancel"),
                    false,
                    cx,
                    |this, _, cx| this.send(ServiceCommand::CancelResolve, cx),
                ),
            ));
            if let Some(picker) = self.torrent_save_to(cx) {
                notices = notices.child(group(&t, vec![picker]).mb_4());
            }
        }
        notices = notices.children(downloads_notice).children(announcement);
        if self.pending_open.is_some() {
            notices = notices.child(
                notice(
                    &t,
                    false,
                    if matches!(
                        self.transfer_availability,
                        crate::services::TransferAvailability::Unavailable { .. }
                    ) {
                        tr("This video opens once downloads are available again.")
                    } else {
                        tr("Checking saved downloads before opening this video…")
                    },
                )
                .mb_4()
                .child(self.button(
                    "cancel-pending-open",
                    None,
                    tr("Cancel"),
                    false,
                    cx,
                    |this, _, cx| {
                        this.pending_open = None;
                        this.open_generation += 1;
                        cx.notify();
                    },
                )),
            );
        }
        if self.page == Page::Videos {
            return pin(body
                .child(self.videos_page(width, notices, has_notices, cx))
                .into_any_element());
        }
        if has_notices {
            body = body.child(if virtual_page {
                self.search_pane(notices, cx).into_any_element()
            } else {
                notices.flex_none().into_any_element()
            });
        }
        let page = match self.page {
            Page::Home => self.home_page(width, cx),
            Page::Videos => unreachable!("Videos owns its notices and search viewport"),
            Page::Shows => self.shows_page(width, cx),
            Page::Music => self.music_page(width, cx),
            Page::History => self.history_page(cx),
            Page::Downloads => self.downloads_page(cx),
            Page::Network => self.network_page(cx),
            _ if self.settings_searching(cx) => self.settings_results(cx),
            Page::Settings => self.revealing_setting(|| self.settings_page(cx)),
            Page::Shortcuts => self.revealing_setting(|| self.shortcuts_page(cx)),
            Page::Messages => self.messages_page(cx),
        };
        body = body
            .child(page.when(!virtual_page, |d| d.flex_none()))
            .children(self.settings_reveal_scroll(cx));
        let body = if virtual_page {
            body.into_any_element()
        } else {
            A11y::new("page-scroll", A11yRole::ScrollArea, self.page.title())
                .scrolling(&self.library_ui_state.page_scroll)
                .scope(body)
        };
        // A scrolling page fades out under the macOS toolbar. Virtual pages
        // keep their controls in place and fade their lists instead.
        if t.style == Style::Mac && !virtual_page {
            let scrolled = self.library_ui_state.page_scroll.offset().y < px(0.);
            return pin(v_flex()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .child(body)
                .children(scroll_edge(&t, t.chrome, scrolled))
                .into_any_element());
        }
        pin(body)
    }

    /// The title above a page, with its actions: Windows' page header,
    /// Kumo's heading and description, Geist's heading-32, Linear's title, or
    /// PostHog's scene title section.
    fn page_header(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let (weight, description, gap_below) = match t.style {
            Style::Windows => (FontWeight::SEMIBOLD, false, 20.),
            Style::Cloudflare => (FontWeight::SEMIBOLD, true, 24.),
            Style::Vercel => (FontWeight::SEMIBOLD, true, 28.),
            Style::Linear => (FontWeight::SEMIBOLD, false, 20.),
            Style::PostHog => (FontWeight::BOLD, true, 16.),
            Style::Mac | Style::Gnome => (FontWeight::SEMIBOLD, false, 20.),
        };
        let mut actions = h_flex().flex_none().gap_2();
        let page_actions = self.page_actions();
        for (index, (name, label, control)) in page_actions.iter().copied().enumerate() {
            actions = actions.child(self.button(
                ("page-button", index),
                Some(name),
                label,
                index + 1 == page_actions.len(),
                cx,
                move |this, w, cx| this.handle(control, w, cx),
            ));
        }
        let title = v_flex()
            .flex_1()
            .min_w(px(0.))
            .gap_1()
            .child(
                div()
                    .text_size(t.font(t.spec.page_title))
                    .font_weight(weight)
                    .child(t.case(self.page_heading(cx))),
            )
            // A Settings category's name says what it holds.
            .when(description && self.page != Page::Settings, |d| {
                d.child(
                    div()
                        // Kumo's page headers set the description in
                        // text-lg, 16 px.
                        .text_size(t.font(match t.style {
                            Style::PostHog => 13.,
                            Style::Cloudflare => 16.,
                            _ => 14.,
                        }))
                        .text_color(t.muted)
                        .child(self.page.description()),
                )
            });
        let header = h_flex()
            .flex_none()
            .when(description, |d| d.items_end())
            .gap_2()
            .mb(px(gap_below))
            .child(title)
            .child(actions);
        match t.style {
            // Lemon UI's SceneDivider under the title section.
            Style::PostHog => header.pb_4().border_b_1().border_color(t.border),
            _ => header,
        }
    }

    /// Page keys work within results and file choosers, including their bottom actions.
    fn with_scroll_keys(
        &self,
        el: Stateful<Div>,
        id: &'static str,
        scroll: &ScrollHandle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let el = el.track_scroll(scroll);
        let scroll = scroll.clone();
        el.track_focus(&self.control_handle(&id.into(), cx))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if modifiers.platform
                    || modifiers.control
                    || modifiers.alt
                    || this.text_focused(window, cx)
                {
                    return;
                }
                if let Some(y) = scroll_key_offset(
                    &event.keystroke.key,
                    scroll.offset().y,
                    scroll.max_offset().height,
                    scroll.bounds().size.height,
                ) {
                    scroll.set_offset(point(scroll.offset().x, y));
                    window.refresh();
                    cx.stop_propagation();
                }
            }))
    }

    fn search_pane(&self, content: Div, cx: &Context<Self>) -> Stateful<Div> {
        self.with_scroll_keys(
            search_pane_layout(content),
            "video-search-scroll",
            &self.library_ui_state.search_scroll,
            cx,
        )
    }

    fn welcome(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let command = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        let pill = t.style == Style::Gnome;
        let round = |b: Stateful<Div>| if pill { b.rounded_full().px_5() } else { b };
        // The drop area doubles as the import's one status area. A long
        // folder name stays on one line, with the whole name in a tooltip.
        let line = |id: &'static str, text: String| {
            let text = SharedString::from(text);
            let hint = text.clone();
            div()
                .id(id)
                .w_full()
                .text_center()
                .truncate()
                .child(text)
                .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
        };
        let drop_area = v_flex()
            .my_3()
            .w(px(440.))
            .max_w_full()
            // Tall enough for its tallest state (icon, line, and button) at
            // the default text size, so changing state doesn't move the
            // page; padded so larger text grows it instead of crowding the
            // dashed border.
            .min_h(px(t.spec.button.0 + 92.))
            .px_4()
            .py_4()
            .items_center()
            .justify_center()
            .gap_2()
            .rounded(px(t.card_radius))
            .border_2()
            .border_dashed()
            .border_color(t.control_hover)
            .text_color(t.muted);
        let drop_area = match self.import_shown(cx) {
            ImportShown::Running {
                label, indicator, ..
            } => drop_area
                .child(if indicator {
                    spinner(t, "welcome-import", 24., t.muted)
                } else {
                    icon("upload", 24., t.muted).into_any_element()
                })
                .child(line("welcome-import-line", label)),
            ImportShown::NothingFound(folder) => drop_area
                .child(icon("circle-alert", 24., t.muted))
                .child(
                    line("welcome-import-line", nothing_found(folder.as_deref()))
                        .text_color(t.text),
                )
                .child(round(self.button(
                    "welcome-choose-folder",
                    Some("folder-open"),
                    tr("Choose Another Folder…"),
                    false,
                    cx,
                    |this, w, cx| this.handle(Control::AddFolder, w, cx),
                ))),
            ImportShown::Idle => drop_area
                .child(icon("upload", 24., t.muted))
                .child(tr("Drop media, folders, playlists, or .torrent files here")),
        };
        v_flex()
            .items_center()
            .gap_3()
            .max_w(px(520.))
            .text_center()
            .child(app_icon(72.))
            .child(
                div()
                    .mt_2()
                    .text_size(t.font(26.))
                    .font_weight(FontWeight::BOLD)
                    .child(tr("Welcome to Flick")),
            )
            .child(
                div()
                    .text_color(t.muted)
                    .child(tr("Play your videos, pick up where you left off, and download or share over BitTorrent.")),
            )
            .child(drop_area)
            .child(
                h_flex()
                    .gap_2()
                    .child(round(self.button(
                        "welcome-open",
                        Some("play"),
                        tr("Open File…"),
                        true,
                        cx,
                        |this, w, cx| this.handle(Control::Open, w, cx),
                    )))
                    .child(round(self.button(
                        "welcome-folder",
                        Some("folder-plus"),
                        tr("Add Folder…"),
                        false,
                        cx,
                        |this, w, cx| this.handle(Control::AddFolder, w, cx),
                    )))
                    .child(round(self.button(
                        "welcome-magnet",
                        Some("magnet"),
                        tr("Paste Link"),
                        false,
                        cx,
                        |this, w, cx| this.handle(Control::PasteMagnet, w, cx),
                    ))),
            )
            .child(self.seeding_choice(cx))
            .child(
                div()
                    .mt_2()
                    .text_size(t.font(12.))
                    .text_color(t.muted)
                    .child(trf(
                        "{0} to search or paste a link  ·  {1} for Settings",
                        &[
                            &crate::i18n::isolate(&format!("{command}K")),
                            &crate::i18n::isolate(&format!("{command},")),
                        ],
                    )),
            )
    }

    /// Whether the search text is a link to download rather than words.
    fn query_is_link(&self) -> bool {
        let query = self.query.trim();
        is_torrent_link(query) || flick_fetch::web_link(query).is_some()
    }

    /// The search words as the page filters and their empty states both
    /// read them: trimmed, and none when the field holds a link to download.
    fn search_words(&self) -> &str {
        if self.query_is_link() {
            ""
        } else {
            self.query.trim()
        }
    }

    /// What a pasted YouTube, X, web, or magnet link offers: a title and a
    /// detail, or why it cannot be downloaded.
    fn link_offer(&self, query: &str) -> Option<Result<(String, String), String>> {
        if is_torrent_link(query) {
            return Some(Ok((
                tr("Download this torrent").into(),
                tr("Magnet link · See its files before downloading").into(),
            )));
        }
        Some(match flick_fetch::web_link(query)? {
            Ok(link @ flick_fetch::WebLink::Archive(_)) => Ok((
                trf("Download from {0}", &[&link.site()]),
                tr("Choose files first").into(),
            )),
            Ok(link @ flick_fetch::WebLink::Page(_)) => Ok((
                trf("Download video from {0}", &[&link.site()]),
                query.to_owned(),
            )),
            Err(error) => Err(format!("{error:#}")),
        })
    }

    /// Library videos whose titles contain every search word, newest first.
    fn search_matches(&self, limit: usize, skip: &HashSet<PathBuf>) -> Vec<(PathBuf, String)> {
        let words = self
            .query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if words.is_empty() {
            return Vec::new();
        }
        self.store
            .data
            .library
            .iter()
            .rev()
            .filter(|video| {
                let title = self.store.data.normalized_title(&video.path).unwrap_or("");
                !skip.contains(&video.path)
                    && words.iter().all(|word| title.contains(word.as_str()))
            })
            .take(limit)
            .map(|video| (video.path.clone(), video.title.clone()))
            .collect()
    }

    /// The menu under the search field: a pasted link to download, or
    /// library matches and online results. Pages underneath never change.
    pub(super) fn search_menu(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let query = self.query.trim();
        // The command center lists the same results while it is open.
        if self.page == Page::Music
            || !self.search_menu
            || query.is_empty()
            || self.palette.is_some()
        {
            self.library_ui_state.search_menu_rows.borrow_mut().clear();
            return None;
        }
        let t = cx.theme().clone();
        let heading = |text: &'static str| {
            div()
                .px_2()
                .pt_2()
                .pb_1()
                .text_size(t.font(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(text)
                .into_any_element()
        };
        let note = |text: SharedString, color: Rgba| {
            div()
                .px_2()
                .py_2()
                .text_size(t.font(12.))
                .text_color(color)
                .child(text)
                .into_any_element()
        };
        let tile = |name: &'static str| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(6.))
                .bg(t.control)
                .child(icon(name, 16., t.text))
        };
        // Children of the list, and which of them are rows, so arrow keys
        // can scroll the focused row into view.
        let mut entries: Vec<AnyElement> = Vec::new();
        let mut rows: Vec<usize> = Vec::new();
        let mut item = |entries: &mut Vec<AnyElement>,
                        leading: Div,
                        title: SharedString,
                        detail: Option<SharedString>,
                        verb: &'static str,
                        action: Rc<MenuAction>| {
            let el = self.search_menu_item(rows.len(), leading, title, detail, verb, action, cx);
            rows.push(entries.len());
            entries.push(el);
        };
        match self.link_offer(query) {
            Some(Ok((title, detail))) => {
                entries.push(heading(tr("Download")));
                item(
                    &mut entries,
                    tile("download"),
                    title.into(),
                    Some(detail.into()),
                    tr("Download"),
                    Rc::new(|this, _, cx| {
                        this.search_menu = false;
                        this.search(cx);
                    }),
                );
            }
            Some(Err(error)) => entries.push(note(error.into(), t.danger)),
            None => {
                // All Videos' grid already shows its own matches; list only
                // what its filter or whole-phrase match leaves out.
                let shown: HashSet<PathBuf> = if self.page == Page::Videos {
                    self.filtered_video_paths().iter().cloned().collect()
                } else {
                    HashSet::new()
                };
                let local = self.search_matches(SEARCH_MENU_MATCHES, &shown);
                let remote = self.remote_search_matches(SEARCH_MENU_MATCHES);
                if !local.is_empty() || !remote.is_empty() {
                    entries.push(heading(tr("In Your Library")));
                }
                for (path, title) in local {
                    let (_, detail) = self.video_detail(&path);
                    let leading = self.poster(&path, &title, 48., 27., 4., cx);
                    item(
                        &mut entries,
                        leading,
                        title.into(),
                        Some(detail.into()),
                        tr("Play"),
                        Rc::new(move |this, window, cx| {
                            this.search_menu = false;
                            this.open(path.clone(), this.chosen_by, window, cx);
                        }),
                    );
                }
                for found in remote {
                    let (server, video) = (found.server_id, found.video_id);
                    item(
                        &mut entries,
                        tile("monitor"),
                        found.title.into(),
                        Some(trf("On {0}", &[&found.server_name]).into()),
                        tr("Play"),
                        Rc::new(move |this, window, cx| {
                            this.search_menu = false;
                            this.open_remote_video(&server, &video, this.chosen_by, window, cx);
                            // Only Home shows remote notices; a failure sets
                            // one, so say it here too.
                            if this.page != Page::Home && this.remote_ui.notice.is_some() {
                                this.error = this.remote_ui.notice.take();
                            }
                        }),
                    );
                }
                entries.push(heading(tr("Online")));
                // One state at a time, as in the command center.
                let online = search_menu_online(
                    query,
                    self.searching,
                    self.search_results.as_ref(),
                    self.search_error.as_deref(),
                );
                match online {
                    None => entries.push(note(
                        tr("Type at least 3 characters to search online.").into(),
                        t.muted,
                    )),
                    Some(Online::Offer) => item(
                        &mut entries,
                        tile("search"),
                        trf("Search online for “{0}”", &[&query]).into(),
                        None,
                        tr("Search"),
                        Rc::new(|this, _, cx| this.search(cx)),
                    ),
                    Some(Online::Failed(reason)) => {
                        entries.push(note(reason.into(), t.danger));
                        item(
                            &mut entries,
                            tile("search"),
                            tr("Try again").into(),
                            None,
                            tr("Search"),
                            Rc::new(|this, _, cx| this.search(cx)),
                        );
                    }
                    Some(Online::NoResults) => entries.push(note(
                        tr("No videos found. Try another title.").into(),
                        t.muted,
                    )),
                    Some(Online::Searching(results) | Online::Found(results)) => {
                        let searching = matches!(online, Some(Online::Searching(_)));
                        // Found with some sources down: say which, beside
                        // what the others found.
                        let unavailable = self
                            .search_results
                            .as_ref()
                            .map(|results| results.unavailable.as_slice())
                            .unwrap_or_default();
                        if !searching && !unavailable.is_empty() {
                            entries.push(note(
                                trf(
                                    "Unavailable sources: {0}. Try again or paste a magnet link.",
                                    &[&unavailable.join(", ")],
                                )
                                .into(),
                                t.muted,
                            ));
                        }
                        for result in results {
                            let source = result.clone();
                            item(
                                &mut entries,
                                tile("download"),
                                result.name.clone().into(),
                                Some(result_detail(result).into()),
                                tr("Download"),
                                Rc::new(move |this, _, cx| {
                                    this.search_menu = false;
                                    this.download_result(&source, cx);
                                }),
                            );
                        }
                        if searching {
                            entries.push(note(
                                if results.is_empty() {
                                    tr("Searching for videos online…").into()
                                } else {
                                    tr("Still searching…").into()
                                },
                                t.muted,
                            ));
                        }
                    }
                }
            }
        }
        let count = rows.len();
        *self.library_ui_state.search_menu_rows.borrow_mut() = rows;
        let viewport = window.viewport_size();
        // Short windows get a shorter list, never one pushed over the field.
        let max_height = (f32::from(viewport.height) - 96.).clamp(120., 440.);
        let list = v_flex()
            .id("search-menu-list")
            .track_scroll(&self.library_ui_state.search_menu_scroll)
            .max_h(px(max_height))
            .overflow_y_scroll()
            .p_1p5()
            .children(entries);
        let panel = popover(&t)
            .id("search-menu")
            .occlude()
            .p_0()
            .w(t.font(440.))
            .max_w(px((f32::from(viewport.width) - 16.).max(240.)))
            .overflow_hidden()
            .text_size(t.font(t.text_size))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // A press on the search field closes this too; the field opens
            // it again, so the pages beneath only ever see one menu.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.search_menu {
                    this.search_menu = false;
                    cx.notify();
                }
            }))
            // Escape is the search field's, which holds this menu.
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let step = match e.keystroke.key.as_str() {
                    "down" => 1,
                    "up" => -1,
                    _ => return,
                };
                cx.stop_propagation();
                this.step_search_menu(step, count, window, cx);
            }))
            .child(list);
        // Fades in when a press on the field shows it; typing shows it at once.
        let panel = match self.overlays.search_menu.entrance() {
            Some(generation) => crate::motion::enter(
                panel,
                ("search-menu-in", generation),
                crate::motion::MENU_IN,
                0.,
                false,
            ),
            None => panel.into_any_element(),
        };
        let panel = A11y::new("search-results", A11yRole::Menu, tr("Search")).scope(panel);
        // Hangs from the field's right edge, as the field sits at the right
        // of the macOS toolbar.
        Some(
            div()
                .absolute()
                .right_0()
                .top(relative(1.))
                .child(
                    deferred(
                        anchored()
                            .anchor(gpui::Corner::TopRight)
                            .offset(point(px(0.), px(4.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(3),
                )
                .into_any_element(),
        )
    }

    /// One search menu row. Enter, Space, or a click runs its action.
    #[allow(clippy::too_many_arguments)]
    fn search_menu_item(
        &self,
        index: usize,
        leading: Div,
        title: SharedString,
        detail: Option<SharedString>,
        verb: &'static str,
        action: Rc<MenuAction>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let id = search_menu_id(index);
        let el = menu_item(t, h_flex().id(id.clone()).relative())
            .gap_3()
            .h_auto()
            .min_h(px(44.))
            .py_1()
            .a11y_click(
                A11y::new(id.clone(), A11yRole::MenuItem, &title)
                    .help(detail.as_ref().map_or("", AsRef::<str>::as_ref))
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.chosen_by = player_ui::Origin::of(event);
                    action(this, window, cx);
                    this.chosen_by = player_ui::Origin::Pointer;
                    cx.notify();
                }),
            )
            .child(leading)
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(div().overflow_hidden().whitespace_nowrap().child(title))
                    .when_some(detail, |d, detail| {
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
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .py_0p5()
                    .rounded(px(t.radius))
                    .bg(if t.style.is_company() {
                        t.inset
                    } else {
                        t.control
                    })
                    .text_size(t.font(12.))
                    .child(verb),
            );
        self.focusable(el, &id, None, t.radius, (-2., -2.), cx)
            .into_any_element()
    }

    /// Moves keyboard focus through the search menu. Up from the first row
    /// returns to the search field.
    pub(super) fn step_search_menu(
        &mut self,
        step: isize,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if count == 0 {
            return;
        }
        let focused = window.focused(cx);
        let current = (0..count)
            .find(|index| Some(self.control_handle(&search_menu_id(*index), cx)) == focused);
        match search_menu_step(current, step, count) {
            Some(index) => {
                self.control_handle(&search_menu_id(index), cx)
                    .focus(window);
                if let Some(child) = self.library_ui_state.search_menu_rows.borrow().get(index) {
                    self.library_ui_state
                        .search_menu_scroll
                        .scroll_to_item(*child);
                }
            }
            None => self.search_input.focus_handle(cx).focus(window),
        }
        self.keyboard_nav = true;
        cx.notify();
    }

    pub(super) fn video_detail(&self, path: &std::path::Path) -> (Option<f32>, String) {
        let data = &self.store.data;
        let duration = data
            .recent_file(path)
            .map(|file| file.duration)
            .filter(|duration| *duration > 0.)
            .or_else(|| data.video(path).map(|video| video.duration))
            .unwrap_or(0.);
        let resume = self.store.resume_position(path);
        let unavailable = self.library_file_unavailable(path);
        let unverified = data.unverified_torrent_file(path).is_some();
        if !unavailable && !unverified && resume > 0. && duration > 0. {
            return (
                Some((resume / duration).clamp(0., 1.) as f32),
                trf("{0} left", &[&format_time(duration - resume)]),
            );
        }
        let state = if unavailable {
            tr("Unavailable")
        } else if unverified {
            tr("Needs verification")
        } else if data.watched(path) {
            tr("Watched")
        } else {
            tr("Not started")
        };
        if duration > 0. {
            (None, format!("{state} · {}", format_time(duration)))
        } else {
            (None, state.into())
        }
    }

    /// Opens the context menu for a video at a window position.
    pub(super) fn open_card_menu(
        &mut self,
        path: PathBuf,
        card: ElementId,
        position: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let continuing = self
            .store
            .data
            .continue_watching()
            .any(|file| file.path == path);
        self.close_menus();
        self.card_menu = Some(CardMenu {
            path,
            card,
            position,
            continuing,
            restore_focus: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
        });
        if self.keyboard_nav {
            self.control_handle(&ElementId::from(("card-menu", 0usize)), cx)
                .focus(window);
        }
        cx.notify();
    }

    /// Mouse and keyboard ways to open a video's context menu: right-click,
    /// Shift+F10, or the Menu key.
    pub(super) fn with_card_menu(
        &self,
        el: Stateful<Div>,
        section: &'static str,
        path: PathBuf,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let card = video_id(section, &path);
        let key_card = card.clone();
        let key_path = path.clone();
        el.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.keyboard_nav = false;
                this.open_card_menu(path.clone(), card.clone(), e.position, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            let key = crate::shortcuts::normalize(&e.keystroke);
            if key == "shift-f10" || key == "menu" {
                cx.stop_propagation();
                let bounds = this.focused_card.get();
                let position = point(bounds.left() + px(12.), bounds.top() + px(24.));
                this.open_card_menu(key_path.clone(), key_card.clone(), position, window, cx);
            }
        }))
    }

    /// Closes any context menu: a card's, a remote card's, a Downloads
    /// row's, or Settings' Language list. True when one was open.
    pub(super) fn close_menus(&mut self) -> bool {
        // A More menu whose row has gone draws nothing, so it is not open.
        let transfer = self
            .transfer_menu
            .as_ref()
            .is_some_and(|menu| !self.transfer_menu_items(&menu.target).is_empty());
        // Nor is a Settings dropdown off Settings.
        let settings = self.settings_menu.is_open()
            && self.view == View::Library
            && matches!(self.page, Page::Settings | Page::Shortcuts);
        let open =
            self.card_menu.is_some() || self.remote_ui.menu.is_some() || transfer || settings;
        self.card_menu = None;
        self.settings_menu.close();
        self.remote_ui.menu = None;
        self.transfer_menu = None;
        open
    }

    pub(super) fn card_menu_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(menu) = &self.transfer_menu {
            let items = self.transfer_menu_items(&menu.target);
            if !items.is_empty() {
                return Some(self.context_menu(menu.position, items, cx));
            }
        }
        let Some(menu) = self.card_menu.as_ref() else {
            let (position, items) = self.remote_card_menu_items()?;
            return Some(self.context_menu(position, items, cx));
        };
        let path = menu.path.clone();
        let music = flick_tags::is_audio(&path);
        let watched = self.store.data.watched(&path);
        let mut items: Vec<(&'static str, &'static str, Rc<MenuAction>)> = Vec::new();
        let p = path.clone();
        items.push((
            "play",
            tr("Play"),
            Rc::new(move |this, w, cx| {
                if music {
                    this.play_song(&p, this.chosen_by, w, cx);
                } else {
                    this.open(p.clone(), this.chosen_by, w, cx);
                }
            }),
        ));
        let p = path.clone();
        let restore_focus = menu.restore_focus.clone();
        items.push((
            "info",
            tr("Edit Tags…"),
            Rc::new(move |this, w, cx| this.edit_tags(p.clone(), restore_focus.clone(), w, cx)),
        ));
        // While a local video plays, this one can follow it.
        if self.path.as_ref().is_some_and(|playing| *playing != path) {
            let p = path.clone();
            items.push((
                "list",
                tr("Play Next"),
                Rc::new(move |this, _, cx| {
                    this.queue.play_next(&p);
                    this.show_status(tr("Plays next"));
                    cx.notify();
                }),
            ));
            let p = path.clone();
            items.push((
                "list",
                tr("Add to Queue"),
                Rc::new(move |this, _, cx| {
                    this.queue.add(&p);
                    this.show_status(tr("Added to the queue"));
                    cx.notify();
                }),
            ));
        }
        let p = path.clone();
        items.push((
            "folder-open",
            tr("Show in Folder"),
            Rc::new(move |_, _, cx| cx.reveal_path(&p)),
        ));
        if music {
            items.push((
                "x",
                tr("Remove from Library"),
                Rc::new(move |this, _, cx| {
                    this.store.data.music.retain(|song| song.path != path);
                    this.rebuild_music();
                    this.maintain_library_cache();
                    cx.notify();
                }),
            ));
        } else {
            let p = path.clone();
            items.push(if watched {
                (
                    "eye-off",
                    tr("Mark as Unwatched"),
                    Rc::new(move |this, _, _| this.store.data.mark_unwatched(&p)),
                )
            } else {
                (
                    "check",
                    tr("Mark as Watched"),
                    Rc::new(move |this, _, _| this.store.data.mark_watched(&p)),
                )
            });
            if menu.continuing {
                let p = path.clone();
                items.push((
                    "x",
                    tr("Remove from Continue Watching"),
                    Rc::new(move |this, _, _| this.store.data.dismiss_from_continue(&p)),
                ));
            }
            let p = path.clone();
            items.push((
                "x",
                tr("Remove from Library"),
                Rc::new(move |this, w, cx| this.remove_library_video(p.clone(), w, cx)),
            ));
            items.push((
                "x",
                tr("Delete File…"),
                Rc::new(move |this, w, cx| this.request_delete_video(path.clone(), w, cx)),
            ));
        }
        let items = items
            .into_iter()
            .map(|(name, label, action)| (name, SharedString::from(label), action))
            .collect();
        Some(self.context_menu(menu.position, items, cx))
    }

    /// A card's context menu at a window position, local or remote. Choosing
    /// an item closes it, runs the action, and saves.
    fn context_menu(
        &self,
        position: gpui::Point<Pixels>,
        items: Vec<MenuItem>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let mut panel = popover(&t)
            .id("card-menu-panel")
            .occlude()
            .min_w(px(220.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && this.close_menus() {
                    cx.stop_propagation();
                    this.focus.focus(window);
                    cx.notify();
                }
            }));
        for (index, (name, label, action)) in items.into_iter().enumerate() {
            let id = ElementId::from(("card-menu", index));
            let item = menu_item(&t, h_flex().id(id.clone()).relative())
                .a11y_click(
                    A11y::new(id.clone(), A11yRole::MenuItem, &label)
                        .focus(self.control_handle(&id, cx)),
                    cx.listener(move |this, event: &ClickEvent, window, cx| {
                        // An item can open a dialog.
                        this.overlays.clicked(event);
                        this.close_menus();
                        this.focus.focus(window);
                        this.chosen_by = player_ui::Origin::of(event);
                        action(this, window, cx);
                        this.chosen_by = player_ui::Origin::Pointer;
                        this.persist();
                        cx.notify();
                    }),
                )
                .child(icon(name, 16., t.muted))
                .child(t.case(label));
            panel = panel.child(self.focusable(item, &id, None, t.radius, (-2., -2.), cx));
        }
        // Opacity only: opened at the pointer, its first item stays under it.
        let panel = match self.overlays.card_menu.entrance() {
            Some(generation) => crate::motion::enter(
                panel,
                ("card-menu-in", generation),
                crate::motion::MENU_IN,
                0.,
                false,
            ),
            None => panel.into_any_element(),
        };
        let panel = A11y::new("card-menu-panel", A11yRole::Menu, "").scope(panel);
        deferred(
            div()
                .id("card-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.close_menus();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _, _, cx| {
                        this.close_menus();
                        cx.notify();
                    }),
                )
                .child(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.))
                        .child(panel),
                ),
        )
        .with_priority(3)
        .into_any_element()
    }

    fn video_has_focus(
        &self,
        section: &'static str,
        path: &std::path::Path,
        cx: &Context<Self>,
    ) -> bool {
        self.keyboard_focused(&video_id(section, path), cx)
            || self.keyboard_focused(&action_id(section, path, FocusSlot::Remove), cx)
            || self.keyboard_focused(&action_id(section, path, FocusSlot::Delete), cx)
    }

    /// The More button that opens a video's card menu. It holds the
    /// Remove focus slot, so Tab reaches it after the card.
    #[allow(clippy::too_many_arguments)]
    fn more_button(
        &self,
        section: &'static str,
        path: &std::path::Path,
        size: f32,
        fg: Rgba,
        hover: Rgba,
        fill: Option<Rgba>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let card = video_id(section, path);
        // Its tooltip would cover the menu it opened.
        let open = self
            .card_menu
            .as_ref()
            .is_some_and(|menu| menu.card == card);
        let path = path.to_owned();
        self.icon_button_tipped(
            action_id(section, &path, FocusSlot::Remove),
            "more-horizontal",
            tr("More Actions").into(),
            !open,
            (size, fg.into(), hover.into(), fill.map(Into::into)),
            cx,
            move |this, e, window, cx| {
                this.open_card_menu(path.clone(), card.clone(), e.position(), window, cx);
            },
        )
    }

    /// Whether the video's More button shows without the pointer over it.
    fn video_more_revealed(
        &self,
        section: &'static str,
        path: &std::path::Path,
        cx: &Context<Self>,
    ) -> bool {
        more_revealed(
            self.video_has_focus(section, path, cx),
            self.card_menu
                .as_ref()
                .is_some_and(|menu| menu.card == video_id(section, path)),
        )
    }

    fn video_actions(
        &self,
        section: &'static str,
        path: &std::path::Path,
        cx: &Context<Self>,
    ) -> Div {
        let t = cx.theme();
        match card_actions(t) {
            // Geist's project cards and Kumo's resource lists keep a card's
            // actions in a More menu: the card's own context menu.
            CardActions::MoreBesideTitle => {
                let size = if t.style == Style::Cloudflare {
                    26.
                } else {
                    24.
                };
                return h_flex().flex_none().child(self.more_button(
                    section,
                    path,
                    size,
                    t.muted,
                    t.control_hover,
                    None,
                    cx,
                ));
            }
            // A list row's More button sits at its end. The row reveals it.
            CardActions::MoreOnHover => {
                return h_flex().flex_none().child(self.more_button(
                    section,
                    path,
                    24.,
                    t.muted,
                    t.control_hover,
                    None,
                    cx,
                ));
            }
            CardActions::Buttons => {}
        }
        // The company styles' small buttons: Linear's 24 px and Lemon UI's
        // xsmall.
        let small = match t.style {
            Style::Linear => Some((24., 8., 12.)),
            Style::PostHog => Some((24., 6., 12.)),
            _ => None,
        };
        let compact = |button: Stateful<Div>| match small {
            Some((height, pad, size)) => button
                .h(px(height))
                .px(px(pad))
                .rounded(px(t.radius.min(6.)))
                .text_size(t.font(size)),
            None => button.text_size(t.font(11.)),
        };
        h_flex()
            .flex_none()
            .gap_1()
            .child(compact(self.button(
                action_id(section, path, FocusSlot::Remove),
                None,
                tr("Remove"),
                false,
                cx,
                {
                    let path = path.to_owned();
                    move |this, w, cx| this.remove_library_video(path.clone(), w, cx)
                },
            )))
            .child(compact(self.button(
                action_id(section, path, FocusSlot::Delete),
                None,
                tr("Delete…"),
                false,
                cx,
                {
                    let path = path.to_owned();
                    move |this, w, cx| this.request_delete_video(path.clone(), w, cx)
                },
            )))
    }

    /// A video card in a grid of `cols` columns holding `count` cards. Arrow
    /// keys move focus between cards; Enter or Space opens the video.
    #[allow(clippy::too_many_arguments)]
    fn video_card(
        &self,
        (section, index): (&'static str, usize),
        (cols, count): (usize, usize),
        path: &std::path::Path,
        title: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let actions = card_actions(t);
        let more = actions == CardActions::MoreBesideTitle;
        let on_poster = actions == CardActions::MoreOnHover;
        let revealed = on_poster && self.video_more_revealed(section, path, cx);
        let (progress, detail) = self.video_detail(path);
        let path = path.to_owned();
        let height = (width * 9. / 16.).round();
        let id = video_id(section, &path);
        let group_name = SharedString::from(format!("{section}-{index}"));
        let menu_path = path.clone();
        let focused_card = self
            .video_has_focus(section, &path, cx)
            .then(|| self.focused_card.clone());
        let kept = super::remote_library_ui::kept_from(
            &self.store.data.remote.kept,
            &self.store.data.remote.servers,
            &path,
        );
        let el = v_flex()
            .id(id.clone())
            .group(group_name.clone())
            .relative()
            .w(px(width))
            .gap_1()
            .cursor_pointer()
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, title)
                    .help(&detail)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.open(path.clone(), player_ui::Origin::of(event), window, cx)
                }),
            )
            .child(
                self.poster_under(
                    &menu_path,
                    title,
                    (width, height, t.card_radius),
                    on_poster.then(|| BadgeYield {
                        group: group_name.clone(),
                        hidden: revealed,
                    }),
                    cx,
                )
                .relative()
                .border_1()
                .border_color(t.border)
                .when_some(kept.filter(|_| width >= 120.), |d, kept| {
                    d.child(super::remote_library_ui::corner_badge(t, kept).left(px(6.)))
                })
                .child(if t.style == Style::Mac {
                    grid_hover_ring(t, group_name.clone())
                } else {
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x00000059))
                        .opacity(0.)
                        .group_hover(group_name.clone(), |s| s.opacity(1.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(44.))
                                .rounded_full()
                                .bg(rgba(0xffffff33))
                                .child(icon("play", 22., rgb(0xffffff))),
                        )
                })
                .when_some(progress, |d, progress| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(8.))
                            .right(px(8.))
                            .bottom(px(8.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgba(0xffffff4d))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(progress))
                                    .rounded_full()
                                    .bg(t.accent),
                            ),
                    )
                })
                // macOS: the card's actions behind one glass More button
                // over the badge corner, shown on hover or keyboard focus.
                // It is drawn over the poster, so nothing moves.
                .when(on_poster, |d| {
                    d.child(
                        reveal_on_hover(poster_more_glass(), group_name.clone(), revealed).child(
                            self.more_button(
                                section,
                                &menu_path,
                                26.,
                                rgb(0xffffff),
                                rgba(0xffffff26),
                                None,
                                cx,
                            ),
                        ),
                    )
                }),
            )
            .child(
                h_flex()
                    .mt_1()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            // Raycast's grid titles are regular weight.
                            .font_weight(if t.style == Style::Mac {
                                FontWeight::NORMAL
                            } else {
                                FontWeight::MEDIUM
                            })
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(title.to_owned()),
                    )
                    .when(more, |d| {
                        d.child(self.video_actions(section, &menu_path, cx))
                    }),
            )
            .child(
                div()
                    // Geist's label-13, Raycast's 13 px subtitles, and
                    // Kumo's 14 px content text.
                    .text_size(t.font(match t.style {
                        Style::Vercel | Style::Mac => 13.,
                        Style::Cloudflare => 14.,
                        _ => 12.,
                    }))
                    .text_color(t.muted)
                    .child(detail),
            )
            .when(actions == CardActions::Buttons, |d| {
                d.child(self.video_actions(section, &menu_path, cx))
            })
            .when_some(focused_card, |d, cell| {
                d.child(
                    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            });
        let el = self.with_card_menu(el, section, menu_path, cx);
        let el = self.with_grid_keys(el, (section, index), (cols, count), cx);
        self.focusable(el, &id, None, t.card_radius, (0., 0.), cx)
            .into_any_element()
    }

    /// Arrow keys move focus within a row-major grid of `count` items with
    /// `cols` columns, and leave it at the edges. Lists use one column.
    fn with_grid_keys(
        &self,
        el: Stateful<Div>,
        (section, index): (&'static str, usize),
        (cols, count): (usize, usize),
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        el.on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let modifiers = event.keystroke.modifiers;
            if modifiers.control || modifiers.platform || modifiers.alt {
                return;
            }
            let virtual_section = this
                .library_ui_state
                .sections
                .borrow()
                .get(section)
                .cloned();
            let mut target_slot = FocusSlot::Primary;
            let target = if event.keystroke.key == "tab" {
                let Some(section_state) = virtual_section.as_ref() else {
                    return;
                };
                let actions = section_state.paths.is_some();
                let focused = window.focused(cx);
                let slot =
                    section_state
                        .paths
                        .as_ref()
                        .and_then(|paths| paths.get(index))
                        .map_or(FocusSlot::Primary, |path| {
                            if focused.as_ref()
                                == Some(&this.control_handle(
                                    &action_id(section, path, FocusSlot::Delete),
                                    cx,
                                ))
                            {
                                FocusSlot::Delete
                            } else if focused.as_ref()
                                == Some(&this.control_handle(
                                    &action_id(section, path, FocusSlot::Remove),
                                    cx,
                                ))
                            {
                                FocusSlot::Remove
                            } else {
                                FocusSlot::Primary
                            }
                        });
                let single = more_menu(cx.theme());
                let Some((target, slot)) =
                    card_tab_target(index, count, slot, modifiers.shift, actions, single)
                else {
                    return;
                };
                target_slot = slot;
                Some(target)
            } else {
                if modifiers.shift {
                    return;
                }
                let Some(step) = GridStep::from_key(&event.keystroke.key) else {
                    return;
                };
                let target = step.target(index, cols, count);
                if target.is_none() {
                    cx.stop_propagation();
                    if matches!(step, GridStep::Left | GridStep::Up) {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    this.keyboard_nav = true;
                    cx.notify();
                    return;
                }
                target
            };
            let Some(target) = target else {
                return;
            };
            cx.stop_propagation();
            this.keyboard_nav = true;
            if let Some(section_state) = virtual_section {
                section_state
                    .scroll
                    .scroll_to_item(target / section_state.columns, ScrollStrategy::Center);
                // GPUI applies the scroll while laying out the next frame,
                // after this view has drawn its scroll edge from the old
                // offset, so draw once more on the frame after it.
                cx.on_next_frame(window, |_, window, cx| {
                    cx.on_next_frame(window, |_, _, cx| cx.notify());
                });
                let id = if target_slot != FocusSlot::Primary {
                    section_state
                        .paths
                        .as_ref()
                        .and_then(|paths| paths.get(target))
                        .map(|path| action_id(section, path, target_slot))
                } else {
                    section_state.ids.get(target).cloned()
                };
                if let Some(id) = id {
                    this.control_handle(&id, cx).focus(window);
                }
            }
            cx.notify();
        }))
    }

    /// A video as a list row: thumbnail, title, progress, and play icon.
    fn video_row(
        &self,
        (section, index): (&'static str, usize),
        count: usize,
        path: &std::path::Path,
        title: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let (progress, detail) = self.video_detail(path);
        let id = video_id(section, path);
        let open_path = path.to_owned();
        // macOS shows a row's More button on hover or keyboard focus, in a
        // place kept for it, so nothing moves.
        let hover_actions = card_actions(t) == CardActions::MoreOnHover;
        let revealed = hover_actions && self.video_more_revealed(section, path, cx);
        let group_name = SharedString::from(format!("{section}-row-{index}"));
        let el = h_flex()
            .id(id.clone())
            .group(group_name.clone())
            .w_full()
            .relative()
            .gap_3()
            .px_3()
            .py_2()
            // Raycast's list rows have 10 px corners on macOS.
            .when(t.style == Style::Mac, |d| d.rounded(px(10.)))
            .cursor_pointer()
            .hover(|s| s.bg(t.row_hover()))
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, title)
                    .help(&detail)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.open(open_path.clone(), player_ui::Origin::of(event), window, cx)
                }),
            )
            .child(self.poster(path, title, 80., 45., t.radius, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(title.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .child(detail),
                    )
                    .when_some(progress, |d, progress| {
                        d.child(
                            div()
                                .w(px(160.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(t.control_hover)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress))
                                        .rounded_full()
                                        .bg(t.accent),
                                ),
                        )
                    }),
            )
            .child({
                let actions = self.video_actions(section, path, cx);
                if hover_actions {
                    reveal_on_hover(actions, group_name, revealed)
                } else {
                    actions
                }
            })
            .child(icon("play", 18., t.muted))
            .when(self.video_has_focus(section, path, cx), |d| {
                let cell = self.focused_card.clone();
                d.child(
                    canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            });
        let el = self.with_card_menu(el, section, path.to_owned(), cx);
        let el = self.with_grid_keys(el, (section, index), (1, count), cx);
        self.focusable(el, &id, None, t.radius, (-RING_INSET, -RING_INSET), cx)
            .into_any_element()
    }

    /// All Videos narrows to the search words; a pasted link is something
    /// to download, not words to match.
    fn filtered_video_paths(&self) -> Rc<[PathBuf]> {
        self.library_ui_state
            .video_paths(&self.store.data, self.search_words(), self.video_filter)
    }

    fn filtered_shows(&self) -> (Rc<[usize]>, Rc<[ElementId]>) {
        let revision = self.store.data.revision();
        let query = self.search_words().to_lowercase();
        let mut cache = self.library_ui_state.shows.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.revision == revision
            && cached.query == query
        {
            return (cached.indices.clone(), cached.ids.clone());
        }
        let shows = self.store.data.shows();
        let mut labels = self.library_ui_state.show_labels.borrow_mut();
        if !labels
            .as_ref()
            .is_some_and(|(old_revision, _)| *old_revision == revision)
        {
            *labels = Some((
                revision,
                shows.iter().map(|show| show.title.to_lowercase()).collect(),
            ));
        }
        let indices: Rc<[usize]> = labels
            .as_ref()
            .unwrap()
            .1
            .iter()
            .enumerate()
            .filter(|(_, title)| title.contains(&query))
            .map(|(index, _)| index)
            .collect();
        let ids = indices
            .iter()
            .map(|index| show_id(&shows[*index]))
            .collect::<Rc<[_]>>();
        *cache = Some(ShowQuery {
            revision,
            query,
            indices: indices.clone(),
            ids: ids.clone(),
        });
        (indices, ids)
    }

    fn register_video_section(
        &self,
        section: &'static str,
        paths: Rc<[PathBuf]>,
        columns: usize,
        scroll: UniformListScrollHandle,
    ) {
        let mut sections = self.library_ui_state.sections.borrow_mut();
        if let Some(previous) = sections.get_mut(section)
            && previous
                .paths
                .as_ref()
                .is_some_and(|old| Rc::ptr_eq(old, &paths))
        {
            previous.columns = columns;
            previous.scroll = scroll;
            return;
        }
        let ids = paths.iter().map(|path| video_id(section, path)).collect();
        sections.insert(
            section,
            VirtualSection {
                ids,
                paths: Some(paths),
                columns,
                scroll,
            },
        );
    }

    /// One scroll owner per page; only GPUI's requested rows create cards or images.
    fn virtual_videos(
        &self,
        section: &'static str,
        paths: Rc<[PathBuf]>,
        columns: usize,
        width: f32,
        list: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let count = paths.len();
        let scroll = self.library_ui_state.scroll(section);
        let scrolled = list_scrolled(&scroll);
        self.register_video_section(section, paths.clone(), columns, scroll.clone());
        let entity = cx.entity().downgrade();
        // Below each poster: the title, detail, and action buttons, or the
        // title row with its More button and the detail.
        let text = if more_menu(cx.theme()) { 60. } else { 104. };
        let row_height = if list {
            cx.theme().font(88.)
        } else {
            px((width * 9. / 16.).round() + 16.) + cx.theme().font(text)
        };
        let measure = first_visible_row(&scroll, row_height, count.div_ceil(columns));
        let viewport = A11y::new(section, A11yRole::ScrollArea, self.page.title())
            .scrolling(&scroll.0.borrow().base_handle);
        let list = uniform_list(section, count.div_ceil(columns), move |range, _, cx| {
            let Some(entity) = entity.upgrade() else {
                return Vec::new();
            };
            entity.update(cx, |this, cx| {
                this.library_ui_state.begin_visible_posters();
                range
                    .map(|row_index| {
                        let mut row = h_flex()
                            .items_start()
                            .gap(px(16.))
                            .h(row_height)
                            .w_full()
                            .px(px(RING_INSET));
                        for index in grid_row_range(row_index, columns, count) {
                            let path = &paths[index];
                            let Some(video) = this.store.data.video(path) else {
                                continue;
                            };
                            row = row.child(if list {
                                this.video_row((section, index), count, path, &video.title, cx)
                            } else {
                                this.video_card(
                                    (section, index),
                                    (columns, count),
                                    path,
                                    &video.title,
                                    width,
                                    cx,
                                )
                            });
                        }
                        row
                    })
                    .collect()
            })
        })
        .with_width_from_item(Some(measure))
        .track_scroll(scroll)
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .a11y_scope(viewport);
        with_list_edge(cx.theme(), list, scrolled)
    }

    /// Home always shows everything; search results open in the search menu.
    fn home_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let gap = 16.;
        let mut page = v_flex().w_full().children(self.remote_notice(cx));
        let (continue_cols, _) = columns(width, 220., gap);
        let (cols, card) = columns(width, 220., gap);
        // Remote entries get their own row so local order is unchanged;
        // local history has no timestamps to interleave them by.
        let remote_continuing = self.remote_continue_cards("", cols, (cols, card), cx);
        let continuing = self
            .store
            .data
            .continue_watching()
            .filter(|v| self.store.data.normalized_recent_title(&v.path).is_some())
            .take(continue_cols)
            .collect::<Vec<_>>();
        if !continuing.is_empty() || !remote_continuing.is_empty() {
            let shown = continuing.len();
            self.register_video_section(
                "continue",
                continuing.iter().map(|v| v.path.clone()).collect(),
                cols,
                UniformListScrollHandle::new(),
            );
            let cards = continuing
                .into_iter()
                .take(cols)
                .enumerate()
                .map(|(i, v)| {
                    self.video_card(("continue", i), (cols, shown), &v.path, &v.title, card, cx)
                })
                .collect();
            page = page
                .child(section_title(&t, tr("Continue Watching")))
                .child(card_grid(cards, cols, gap))
                .when(!remote_continuing.is_empty(), |d| {
                    d.child(div().h(px(if shown > 0 { 22. } else { 0. })))
                        .child(card_grid(remote_continuing, cols, gap))
                })
                .child(div().h(px(28.)));
        }
        let remote = self.remote_sections(width, "", cx);
        if self.store.data.library.is_empty() && !self.store.data.remote.servers.is_empty() {
            // Only remote libraries: no empty local section above them.
            return page.children(remote);
        }
        let (cols, card) = columns(width, 180., gap);
        let added = self
            .store
            .data
            .library
            .iter()
            .rev()
            .filter(|v| self.store.data.normalized_title(&v.path).is_some())
            .take(cols * 2)
            .collect::<Vec<_>>();
        // "See All" over nothing leads nowhere.
        let see_all = (!added.is_empty()).then(|| {
            self.focusable(
                div()
                    .id("see-all")
                    .relative()
                    .mb_2()
                    .text_size(t.font(12.))
                    .text_color(t.accent_text)
                    .cursor_pointer()
                    .child(t.case(tr("See All")))
                    .a11y_click(
                        A11y::button("see-all", tr("See All"))
                            .focus(self.control_handle(&"see-all".into(), cx)),
                        cx.listener(|this, _, window, cx| this.show_page(Page::Videos, window, cx)),
                    ),
                &"see-all".into(),
                None,
                t.radius,
                (2., 0.),
                cx,
            )
        });
        page = page.child(
            h_flex()
                .justify_between()
                .child(section_title(&t, tr("Recently Added")))
                .children(see_all),
        );
        if added.is_empty() {
            page = page.child(self.library_empty(cx));
        } else {
            let shown = added.len();
            self.register_video_section(
                "recent",
                added.iter().map(|v| v.path.clone()).collect(),
                cols,
                UniformListScrollHandle::new(),
            );
            let cards = added
                .into_iter()
                .take(cols * 2)
                .enumerate()
                .map(|(i, v)| {
                    self.video_card(("recent", i), (cols, shown), &v.path, &v.title, card, cx)
                })
                .collect();
            page = page.child(card_grid(cards, cols, gap));
        }
        page.children(remote)
    }

    fn videos_page(&self, width: f32, notices: Div, has_notices: bool, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let gap = 16.;
        let filter = self.segmented(
            "video-filter",
            &[
                (VideoFilter::All, tr("All")),
                (VideoFilter::Unwatched, tr("Unwatched")),
                (VideoFilter::InProgress, tr("In Progress")),
            ],
            self.video_filter,
            cx,
            |this, filter, _, cx| {
                this.video_filter = filter;
                cx.notify();
            },
        );
        let view = self.store.data.library_view;
        let sort = self.segmented(
            "video-sort",
            &[
                (Sort::Added, tr("Date Added")),
                (Sort::Title, tr("Title")),
                (Sort::Watched, tr("Last Watched")),
            ],
            view.sort,
            cx,
            |this, sort, _, cx| {
                this.store.data.library_view.sort = sort;
                this.persist();
                cx.notify();
            },
        );
        let layout = self.segmented(
            "video-layout",
            &[(false, tr("Grid")), (true, tr("List"))],
            view.list,
            cx,
            |this, list, _, cx| {
                this.store.data.library_view.list = list;
                this.persist();
                cx.notify();
            },
        );
        let paths = self.filtered_video_paths();
        let mut page = v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .when(has_notices, |d| d.child(self.search_pane(notices, cx)))
            .child(
                h_flex()
                    .flex_none()
                    .mb_4()
                    .gap_3()
                    .flex_wrap()
                    .child(filter)
                    .child(sort)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .child(format!("{} videos", paths.len())),
                    )
                    .child(layout),
            );
        if paths.is_empty() {
            return page.child(if self.store.data.library.is_empty() {
                self.library_empty(cx)
            } else {
                self.no_matching_videos(cx)
            });
        }
        if view.list {
            return page.child(self.virtual_videos("library-row", paths, 1, width, true, cx));
        }
        let (cols, card) = columns(width - RING_INSET * 2., 180., gap);
        page = page.child(self.virtual_videos("library", paths, cols, card, false, cx));
        page
    }

    /// Shows found in the library, or one show's episodes by season.
    fn shows_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let (shows, show_ids) = self.filtered_shows();
        let selected = self.selected_show.as_ref().and_then(|key| {
            shows
                .iter()
                .filter_map(|index| self.store.data.shows().get(*index))
                .find(|show| {
                    show.episodes
                        .first()
                        .is_some_and(|(episode, _)| episode.show_key() == *key)
                })
        });
        if let Some(show) = selected {
            let count = show.episodes.len();
            let watched = count - self.library_ui_state.show_unwatched(&self.store.data, show);
            let mut page = v_flex().flex_1().min_h(px(0.)).w_full().child(
                h_flex()
                    .flex_none()
                    .mb_4()
                    .gap_3()
                    .child(self.button(
                        "all-shows",
                        Some("arrow-left"),
                        tr("All Shows"),
                        false,
                        cx,
                        |this, _, cx| {
                            this.selected_show = None;
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(show.title.clone()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .child(trf("{0} episodes · {1} watched", &[&count, &watched])),
                    ),
            );
            let key = self.selected_show.as_deref().unwrap_or_default();
            let scroll = self.library_ui_state.scroll(&format!("episodes:{key}"));
            let revision = self.store.data.revision();
            let (episodes, paths) = {
                let mut cache = self.library_ui_state.episodes.borrow_mut();
                if !cache
                    .as_ref()
                    .is_some_and(|cached| cached.revision == revision && cached.key == key)
                {
                    *cache = Some(EpisodeQuery {
                        revision,
                        key: key.to_owned(),
                        episodes: show.episodes.clone().into(),
                        paths: show.episodes.iter().map(|(_, path)| path.clone()).collect(),
                    });
                }
                let cached = cache.as_ref().unwrap();
                (cached.episodes.clone(), cached.paths.clone())
            };
            self.register_video_section("episode", paths, 1, scroll.clone());
            let entity = cx.entity().downgrade();
            let measure = first_visible_row(&scroll, t.font(88.), count);
            let viewport = A11y::new("episode-list", A11yRole::ScrollArea, &show.title)
                .scrolling(&scroll.0.borrow().base_handle);
            let scrolled = list_scrolled(&scroll);
            let list = uniform_list("episode-list", count, move |range, _, cx| {
                let Some(entity) = entity.upgrade() else {
                    return Vec::new();
                };
                entity.update(cx, |this, cx| {
                    this.library_ui_state.begin_visible_posters();
                    range
                        .map(|index| {
                            let (episode, path) = &episodes[index];
                            let title = trf(
                                "Season {0} · {1} · {2}",
                                &[
                                    &episode.season,
                                    &episode.label(),
                                    &crate::model::file_title(path),
                                ],
                            );
                            div()
                                .h(cx.theme().font(88.))
                                .w_full()
                                .px(px(RING_INSET))
                                .child(this.video_row(("episode", index), count, path, &title, cx))
                        })
                        .collect()
                })
            })
            .with_width_from_item(Some(measure))
            .track_scroll(scroll)
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .a11y_scope(viewport);
            page = page.child(with_list_edge(&t, list, scrolled));
            return page;
        }
        if shows.is_empty() {
            return v_flex().child(self.no_shows(cx));
        }
        let gap = 16.;
        let (cols, card) = columns(width - RING_INSET * 2., 180., gap);
        let count = shows.len();
        let scroll = self.library_ui_state.scroll("shows");
        let scrolled = list_scrolled(&scroll);
        self.library_ui_state
            .register("show", show_ids, cols, scroll.clone());
        let entity = cx.entity().downgrade();
        let measure = first_visible_row(
            &scroll,
            px((card * 9. / 16.).round() + gap) + t.font(68.),
            count.div_ceil(cols),
        );
        let viewport = A11y::new("shows-grid", A11yRole::ScrollArea, self.page.title())
            .scrolling(&scroll.0.borrow().base_handle);
        let edge = scroll_edge(&t, t.window, scrolled);
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .relative()
            .child(
                uniform_list("shows-grid", count.div_ceil(cols), move |range, _, cx| {
                    let Some(entity) = entity.upgrade() else {
                        return Vec::new();
                    };
                    entity.update(cx, |this, cx| {
                        this.library_ui_state.begin_visible_posters();
                        range
                            .map(|row| {
                                h_flex()
                                    .items_start()
                                    .gap(px(gap))
                                    .w_full()
                                    .px(px(RING_INSET))
                                    .h(px((card * 9. / 16.).round() + gap) + cx.theme().font(68.))
                                    .children(grid_row_range(row, cols, count).filter_map(
                                        |index| {
                                            this.store.data.shows().get(shows[index]).map(|show| {
                                                this.show_card(index, (cols, count), show, card, cx)
                                            })
                                        },
                                    ))
                            })
                            .collect()
                    })
                })
                .with_width_from_item(Some(measure))
                .track_scroll(scroll)
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .a11y_scope(viewport),
            )
            // Over the list, so it fades under the controls above it.
            .children(edge)
    }

    fn show_card(
        &self,
        index: usize,
        (cols, count): (usize, usize),
        show: &flick_core::library::Show,
        width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let key = show
            .episodes
            .first()
            .map(|(e, _)| e.show_key())
            .unwrap_or_default();
        let unwatched = self.library_ui_state.show_unwatched(&self.store.data, show);
        let detail = match unwatched {
            0 => trf("{0} episodes · all watched", &[&show.episodes.len()]),
            n => trf("{0} episodes · {1} unwatched", &[&show.episodes.len(), &n]),
        };
        let id = show_id(show);
        let el = v_flex()
            .id(id.clone())
            .relative()
            .w(px(width))
            .gap_1()
            .cursor_pointer()
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, &show.title)
                    .help(&detail)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.selected_show = Some(key.clone());
                    if this.keyboard_nav
                        && let Some(path) = this
                            .store
                            .data
                            .shows()
                            .iter()
                            .find(|show| {
                                show.episodes
                                    .first()
                                    .is_some_and(|(e, _)| e.show_key() == key)
                            })
                            .and_then(|show| show.episodes.first())
                            .map(|(_, path)| path)
                    {
                        this.control_handle(&video_id("episode", path), cx)
                            .focus(window);
                    }
                    cx.notify();
                }),
            )
            .child(
                match show.episodes.first() {
                    Some((_, path)) => self.poster(
                        path,
                        &show.title,
                        width,
                        (width * 9. / 16.).round(),
                        t.card_radius,
                        cx,
                    ),
                    None => thumbnail(
                        &show.title,
                        width,
                        (width * 9. / 16.).round(),
                        t.card_radius,
                        flat_placeholder(t),
                    ),
                }
                .border_1()
                .border_color(t.border),
            )
            .child(
                div()
                    .mt_1()
                    .font_weight(FontWeight::MEDIUM)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(show.title.clone()),
            )
            .child(
                div()
                    .text_size(t.font(12.))
                    .text_color(t.muted)
                    .child(detail),
            );
        let el = self.with_grid_keys(el, ("show", index), (cols, count), cx);
        self.focusable(el, &id, None, t.card_radius, (0., 0.), cx)
            .into_any_element()
    }

    fn history_page(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let count = self.store.data.recent.len();
        if count == 0 {
            let browse = if self.store.data.library.is_empty() {
                self.button(
                    "empty-history-open",
                    Some("play"),
                    tr("Open File…"),
                    true,
                    cx,
                    |this, w, cx| this.handle(Control::Open, w, cx),
                )
            } else {
                self.button(
                    "empty-history-browse",
                    Some("library"),
                    tr("Browse All Videos"),
                    true,
                    cx,
                    |this, w, cx| this.show_page(Page::Videos, w, cx),
                )
            };
            return v_flex().child(
                empty_state(
                    &t,
                    "history",
                    tr("Nothing watched yet"),
                    tr("Videos you play appear here so you can pick up where you left off."),
                )
                .child(empty_actions([browse])),
            );
        }
        let paths = {
            let revision = self.store.data.revision();
            let mut cache = self.library_ui_state.history.borrow_mut();
            if !cache
                .as_ref()
                .is_some_and(|(old_revision, _)| *old_revision == revision)
            {
                *cache = Some((
                    revision,
                    self.store
                        .data
                        .recent
                        .iter()
                        .map(|video| video.path.clone())
                        .collect(),
                ));
            }
            cache.as_ref().unwrap().1.clone()
        };
        let scroll = self.library_ui_state.scroll("history");
        let edge = scroll_edge(&t, t.window, list_scrolled(&scroll));
        self.register_video_section("history", paths.clone(), 1, scroll.clone());
        let entity = cx.entity().downgrade();
        let measure = first_visible_row(&scroll, t.font(88.), count);
        let viewport = A11y::new("history-list", A11yRole::ScrollArea, self.page.title())
            .scrolling(&scroll.0.borrow().base_handle);
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .relative()
            .child(
                uniform_list("history-list", count, move |range, _, cx| {
                    let Some(entity) = entity.upgrade() else {
                        return Vec::new();
                    };
                    entity.update(cx, |this, cx| {
                        this.library_ui_state.begin_visible_posters();
                        range
                            .map(|index| {
                                let path = &paths[index];
                                let row = div().h(cx.theme().font(88.)).w_full().px(px(RING_INSET));
                                let Some(video) = this.store.data.recent_file(path) else {
                                    return row;
                                };
                                row.child(this.video_row(
                                    ("history", index),
                                    count,
                                    path,
                                    &video.title,
                                    cx,
                                ))
                            })
                            .collect()
                    })
                })
                .with_width_from_item(Some(measure))
                .track_scroll(scroll)
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .a11y_scope(viewport),
            )
            // Over the list, so it fades under the controls above it.
            .children(edge)
    }

    /// The library's own empty state: an import running into it, an import
    /// that found nothing, or nothing added yet.
    fn library_empty(&self, cx: &Context<Self>) -> Div {
        if let Some(import) = self.import_empty_state(cx) {
            return import;
        }
        let t = cx.theme();
        empty_state(
            t,
            "library",
            tr("No videos in your library yet"),
            tr("Add videos or a folder, or drop them here."),
        )
        .child(empty_actions([
            self.add_folder_button("empty-add-folder", tr("Add Folder…"), true, cx),
            self.add_videos_button(cx),
        ]))
    }

    /// The import in a page's empty state: running, or found nothing. The
    /// pages that draw it ([`Self::page_draws_import`]) call this first.
    pub(super) fn import_empty_state(&self, cx: &Context<Self>) -> Option<Div> {
        let t = cx.theme();
        match self.import_shown(cx) {
            ImportShown::Running {
                label, indicator, ..
            } => {
                let glyph = if indicator {
                    spinner(t, "import-spinner", 28., t.muted)
                } else {
                    icon("library", 40., t.muted).into_any_element()
                };
                Some(empty_state_with(
                    t,
                    glyph,
                    label,
                    tr("Large folders can take a moment."),
                ))
            }
            ImportShown::NothingFound(folder) => Some(
                empty_state(
                    t,
                    "circle-alert",
                    nothing_found(folder.as_deref()),
                    tr("Flick looks for video and audio files, including in subfolders."),
                )
                .child(empty_actions([
                    self.add_folder_button(
                        "empty-choose-folder",
                        tr("Choose Another Folder…"),
                        true,
                        cx,
                    ),
                    self.add_videos_button(cx),
                ])),
            ),
            ImportShown::Idle => None,
        }
    }

    fn add_folder_button(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        self.button(
            id,
            Some("folder-plus"),
            label,
            primary,
            cx,
            |this, w, cx| this.handle(Control::AddFolder, w, cx),
        )
    }

    fn add_videos_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        self.button(
            "empty-add-videos",
            Some("plus"),
            tr("Add Files…"),
            false,
            cx,
            |this, w, cx| this.handle(Control::AddVideos, w, cx),
        )
    }

    /// All Videos when the filter or the search words leave nothing.
    fn no_matching_videos(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let query = self.search_words();
        let (title, detail) = match (query.is_empty(), self.video_filter) {
            (false, _) => (
                format!("No videos match \u{201c}{query}\u{201d}"),
                tr("Check the spelling, or find it online from the search field."),
            ),
            (true, VideoFilter::Unwatched) => (
                tr("Everything here has been watched").into(),
                tr("Videos you haven't played to the end show under Unwatched."),
            ),
            (true, VideoFilter::InProgress) => (
                tr("Nothing in progress").into(),
                tr("Videos you've started and not finished show under In Progress."),
            ),
            (true, VideoFilter::All) => (tr("No matching videos").into(), ""),
        };
        empty_state(t, "library", title, detail).child(empty_actions([self.button(
            "empty-show-all",
            None,
            tr("Show All Videos"),
            false,
            cx,
            |this, _, cx| {
                this.video_filter = VideoFilter::All;
                this.search_input
                    .update(cx, |input, cx| input.set_value("", cx));
                this.query.clear();
                cx.notify();
            },
        )]))
    }

    /// Shows with no episodes found, or none matching the search words.
    fn no_shows(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let query = self.search_words();
        if !query.is_empty() {
            return empty_state(
                t,
                "library",
                format!("No shows match \u{201c}{query}\u{201d}"),
                tr("Check the spelling, or clear the search to see every show."),
            )
            .child(empty_actions([self.button(
                "empty-clear-search",
                None,
                tr("Clear Search"),
                false,
                cx,
                |this, _, cx| {
                    this.search_input
                        .update(cx, |input, cx| input.set_value("", cx));
                    this.query.clear();
                    cx.notify();
                },
            )]));
        }
        // An import started here (Add Folder…) shows where it was started.
        if let Some(import) = self.import_empty_state(cx) {
            return import;
        }
        empty_state(
            t,
            "library",
            tr("No shows yet"),
            tr("Episodes named like Show S01E02, Show 1x02, or Show/Season 1/02 appear here."),
        )
        .child(empty_actions([self.add_folder_button(
            "empty-shows-folder",
            tr("Add Folder…"),
            false,
            cx,
        )]))
    }

    /// Downloads with no rows: saved transfers still being restored, the
    /// transfer service unavailable, or nothing yet.
    fn downloads_empty(&self, view: &DownloadsView, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let restoring = |glyph: AnyElement| {
            empty_state_with(
                t,
                glyph,
                tr("Checking saved downloads…"),
                tr("Transfers from last time appear here once their files are checked."),
            )
        };
        match view {
            // The same space, blank, until the check passes its delay.
            DownloadsView::Reserved => {
                restoring(icon("download", 40., t.muted).into_any_element()).invisible()
            }
            DownloadsView::Restoring => restoring(spinner(t, "downloads-restoring", 28., t.muted)),
            DownloadsView::Unavailable {
                message,
                retrying,
                spinner: spinning,
            } => empty_state_with(
                t,
                if *spinning {
                    spinner(t, "downloads-retrying", 28., t.muted)
                } else {
                    icon("circle-alert", 40., t.muted).into_any_element()
                },
                tr("Downloads are unavailable"),
                unavailable_text(message),
            )
            .child(empty_actions([self.retry_transfers_button(
                "retry-transfers",
                tr("Retry"),
                *retrying,
                cx,
            )])),
            DownloadsView::Empty => empty_state(
                t,
                "download",
                tr("No transfers yet"),
                tr("Search for a video, paste a link, or share your own files."),
            )
            .child(empty_actions([
                self.button(
                    "empty-paste-link",
                    Some("magnet"),
                    tr("Paste Link"),
                    true,
                    cx,
                    |this, w, cx| this.handle(Control::PasteMagnet, w, cx),
                ),
                self.button(
                    "empty-share",
                    Some("share-2"),
                    tr("Share Files…"),
                    false,
                    cx,
                    |this, w, cx| this.handle(Control::Share, w, cx),
                ),
            ])),
        }
    }

    /// The line under this computer's name when other machines are paired
    /// and it has no transfers to list. Unavailable leaves it out: the
    /// notice above says why.
    fn local_transfers_line(&self, view: &DownloadsView, cx: &Context<Self>) -> Option<Div> {
        let t = cx.theme();
        let line =
            |text: &'static str| div().text_size(t.font(12.)).text_color(t.muted).child(text);
        match view {
            DownloadsView::Reserved => Some(line(tr("Checking saved downloads…")).invisible()),
            DownloadsView::Restoring => Some(line(tr("Checking saved downloads…"))),
            DownloadsView::Unavailable { .. } => None,
            DownloadsView::Empty => Some(line(tr("No transfers on this computer."))),
        }
    }

    /// Retry for unavailable downloads. It keeps one width whichever label
    /// it shows, so the notice beside it doesn't rewrap. While the retry
    /// checks, it says so and looks busy: dimmed, with no hover, press, or
    /// click. It keeps its ID, so keyboard focus stays on it.
    fn retry_transfers_button(
        &self,
        id: &'static str,
        label: &'static str,
        retrying: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let id = ElementId::from(id);
        let mut frame = button_frame(t, div().id(id.clone()), &button_look(t, true));
        let el = if retrying {
            // The frame's resting style alone: no hover or press style.
            let mut busy = div().id(id.clone());
            *busy.style() = frame.style().clone();
            busy.opacity(0.6)
                .a11y(A11y::button(id.clone(), tr("Retrying…")).disabled(true))
        } else {
            frame
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.control_pressed = true),
                )
                .a11y_click(
                    A11y::new(id.clone(), A11yRole::Button, label)
                        .focus(self.control_handle(&id, cx)),
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.retry_transfers(cx);
                    }),
                )
        };
        let retry_label = tr("Retrying…");
        let shown = if retrying { retry_label } else { label };
        // Both labels laid out with no height reserve the wider one's width.
        let room = |text: &'static str| div().h_0().invisible().child(t.case(text));
        let label = v_flex()
            .items_center()
            .child(t.case(shown))
            .child(room(label))
            .child(room(retry_label));
        self.focusable(el.child(label), &id, None, t.radius, (0., 0.), cx)
    }

    /// This computer's transfers, from the one state that knows.
    pub(super) fn local_transfers(&self) -> DownloadsEmpty {
        DownloadsEmpty::of(
            &self.transfer_availability,
            self.transfers_known,
            self.library_ui_state.transfers_retry.as_deref(),
        )
    }

    /// This computer's transfers with timing applied: a check waits for the
    /// loading delay and then stays its minimum. Called from the events
    /// too, so the clock starts with the check even off the Downloads page.
    /// Only an indicator a frame drew (`rendering`) is held for its minimum:
    /// a check that passed its delay between frames and settled empty shows
    /// "No transfers yet" straight away.
    fn local_downloads(&self, rendering: bool, cx: &Context<Self>) -> DownloadsView {
        let local = self.local_transfers();
        let mut state = self.library_ui_state.downloads_wait.borrow_mut();
        let (wait, last_check) = &mut *state;
        let shown = wait.update(local.checking());
        if !shown {
            *last_check = None;
        } else if rendering && local.checking() {
            *last_check = Some(local.clone());
        }
        redraw_when_due(wait, cx);
        downloads_view(
            &local,
            !self.downloads.is_empty(),
            shown,
            last_check.as_ref(),
        )
    }

    /// Retry downloads after the transfer service failed to start. The
    /// unavailable state stays, with its button, until the retry settles.
    fn retry_transfers(&mut self, cx: &mut Context<Self>) {
        let crate::services::TransferAvailability::Unavailable { message, .. } =
            &self.transfer_availability
        else {
            // Already checking.
            return;
        };
        let message = message.clone();
        match self.services.send(ServiceCommand::RetryTransfers) {
            Ok(()) => {
                self.library_ui_state.transfers_retry = Some(message);
                self.transfer_availability = crate::services::TransferAvailability::Checking;
                self.local_downloads(false, cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    fn downloads_page(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let mut page = v_flex().w_full().child(self.seeding_choice(cx));
        if let Some(path) = &self.checking_share {
            page = page.child(
                notice(
                    &t,
                    false,
                    trf(
                        "Checking files… {0} · creating piece hashes",
                        &[&path.display()],
                    ),
                )
                .mb_3(),
            );
        }
        if let Some(torrent) = &self.pending_torrent {
            page = page
                .child(self.torrent_sheet(torrent, cx))
                .child(div().h(px(28.)));
        }
        if let Some(sheet) = self.remote_torrent_sheet(cx) {
            page = page.child(sheet).child(div().h(px(28.)));
        }
        page = page
            .children(self.link_sheet(cx))
            .children(self.share_sheet(cx))
            .child(self.link_downloads(cx));
        if let Some(magnet) = &self.shared_magnet {
            let magnet = magnet.clone();
            let ready = match &self.remote_ui.save_to.shared_on {
                Some(name) => trf(
                    "Share link ready. {0} keeps sharing while it is on.",
                    &[&name],
                ),
                None => tr("Share link ready. Keep Flick open while others download.").to_owned(),
            };
            page = page.child(
                v_flex()
                    .mb_6()
                    .gap_2()
                    .child(notice(&t, false, ready).child(self.button(
                        "copy-magnet",
                        Some("copy"),
                        tr("Copy Magnet Link"),
                        false,
                        cx,
                        move |this, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(magnet.clone()));
                            this.show_status(tr("Copied magnet link"));
                            cx.notify();
                        },
                    )))
                    .child(self.text_field(&self.magnet_field, cx)),
            );
        }
        let machines = self.remote.machine_transfers(&self.store.data);
        let remote_transfers = machines.iter().any(|m| !m.transfers.is_empty());
        let kept = self.kept_rows(cx);
        let queued = !self.store.data.remote.queued.is_empty();
        let draws_empty = self.downloads.is_empty()
            && self.fetches.is_empty()
            && machines.is_empty()
            && kept.is_none()
            && !queued;
        let local = self.local_downloads(
            draws_local_check(
                draws_empty,
                !machines.is_empty(),
                self.downloads.is_empty() && kept.is_none(),
            ),
            cx,
        );
        if draws_empty {
            page = page.child(self.downloads_empty(&local, cx));
        } else {
            // Rows from links or other machines show, but this computer's
            // transfers still say why they're missing, with the Retry the
            // notices leave to this page.
            if let DownloadsView::Unavailable {
                message, retrying, ..
            } = &local
            {
                page = page.child(notice(&t, true, unavailable_notice(message)).mb_4().child(
                    self.retry_transfers_button("retry-transfers", tr("Retry"), *retrying, cx),
                ));
            }
            if !self.downloads.is_empty() || remote_transfers {
                // Pause All and Resume All cover every machine.
                let all_paused = self
                    .downloads
                    .iter()
                    .all(|d| d.state == flick_torrent::TransferState::Paused)
                    && machines.iter().all(|m| {
                        m.transfers
                            .iter()
                            .all(|row| row.phase == flick_remote::protocol::TransferPhase::Paused)
                    });
                page = page.child(
                    h_flex()
                        .justify_between()
                        .mb_2()
                        .child(section_title(&t, tr("Transfers")))
                        .child(self.button(
                            "pause-all-transfers",
                            None,
                            if all_paused {
                                tr("Resume All")
                            } else {
                                tr("Pause All")
                            },
                            false,
                            cx,
                            move |this, _, cx| {
                                if !this.downloads.is_empty() {
                                    this.send(
                                        if all_paused {
                                            ServiceCommand::ResumeAll
                                        } else {
                                            ServiceCommand::PauseAll
                                        },
                                        cx,
                                    );
                                }
                                this.pause_remote_machines(all_paused);
                                cx.notify();
                            },
                        )),
                );
            }
            if !machines.is_empty() {
                // With no rows, this computer's name needs its line. While
                // unavailable it has none, since the notice above says why,
                // so the name goes too rather than heading nothing.
                let no_rows = self.downloads.is_empty() && kept.is_none();
                let line = no_rows
                    .then(|| self.local_transfers_line(&local, cx))
                    .flatten();
                if !no_rows || line.is_some() {
                    page = page
                        .child(section_title(&t, crate::remote_client::this_machine_name()))
                        .children(line);
                }
            }
            if !self.downloads.is_empty() {
                let rows = self
                    .downloads
                    .iter()
                    .map(|download| self.transfer_row(download, cx))
                    .collect();
                page = page.child(group(&t, rows));
            }
            page = page
                .children(kept)
                .children(self.remote_download_sections(&machines, cx));
        }
        page.child(
            h_flex()
                .mt_4()
                .gap_2()
                .text_size(t.font(12.))
                .text_color(t.muted)
                .child(icon("info", 14., t.muted))
                .child(tr("Transfers and sharing run only while Flick is open.")),
        )
    }

    fn transfer_row(
        &self,
        download: &flick_torrent::TransferSnapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        use flick_torrent::TransferState;
        let id = download.infohash.clone();
        let paused = matches!(download.state, TransferState::Paused | TransferState::Error);
        let playable = download.files.iter().find(|file| {
            file.selected
                && file.verified_bytes == file.length
                && !matches!(
                    download.state,
                    TransferState::Checking | TransferState::Error
                )
                && flick_core::library::is_video(&file.path)
        });
        let mut actions = h_flex().flex_wrap().gap_2();
        if let Some(file) = playable {
            let path = file.path.clone();
            let infohash = id.clone();
            let index = file.index;
            actions = actions.child(self.button(
                SharedString::from(format!("play-{id}")),
                Some("play"),
                tr("Play"),
                false,
                cx,
                move |this, w, cx| {
                    this.store
                        .data
                        .restore_torrent_video(&path, &infohash, index);
                    this.open(path.clone(), this.chosen_by, w, cx);
                },
            ));
        }
        // A video still downloading plays from verified pieces, fetching
        // those near the playhead first.
        let streamable = download.files.iter().find(|file| {
            playable.is_none()
                && file.selected
                && file.verified_bytes < file.length
                && download.state == TransferState::Downloading
                && flick_core::library::is_video(&file.path)
        });
        if let Some(file) = streamable {
            let path = file.path.clone();
            let infohash = id.clone();
            let index = file.index;
            actions = actions.child(self.button(
                SharedString::from(format!("watch-{id}")),
                Some("play"),
                tr("Watch Now"),
                false,
                cx,
                move |this, w, cx| {
                    this.store
                        .data
                        .restore_torrent_video(&path, &infohash, index);
                    this.open(path.clone(), this.chosen_by, w, cx);
                },
            ));
        }
        let toggle_id = id.clone();
        actions = actions
            .child(self.button(
                SharedString::from(format!("pause-{id}")),
                Some(if paused { "play" } else { "pause" }),
                if paused { tr("Resume") } else { tr("Pause") },
                false,
                cx,
                move |this, _, cx| {
                    this.send(
                        if paused {
                            ServiceCommand::Resume(toggle_id.clone())
                        } else {
                            ServiceCommand::Pause(toggle_id.clone())
                        },
                        cx,
                    )
                },
            ))
            .child(self.transfer_more_button(
                SharedString::from(format!("more-{id}")),
                TransferTarget::Local(id),
                cx,
            ));
        self.transfer_entry(
            SharedString::from(download.infohash.clone()).into(),
            &RowFigures::local(download),
            actions,
            cx,
        )
    }

    /// A Downloads row's More button: Export, Remove, and Delete live in
    /// its menu so each row keeps only Play and Pause beside it.
    pub(super) fn transfer_more_button(
        &self,
        id: SharedString,
        target: TransferTarget,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        // The menu opens where the button was clicked, so it needs the event.
        self.icon_button_with_event(
            id,
            "more-horizontal",
            tr("More Actions"),
            cx,
            move |this, e, window, cx| {
                this.close_menus();
                this.transfer_menu = Some(TransferMenu {
                    position: e.position(),
                    target: target.clone(),
                });
                if this.keyboard_nav {
                    this.control_handle(&ElementId::from(("card-menu", 0usize)), cx)
                        .focus(window);
                }
                cx.notify();
            },
        )
    }

    /// The More menu of a Downloads row on this computer or another one.
    fn transfer_menu_items(&self, target: &TransferTarget) -> Vec<MenuItem> {
        let id = match target {
            TransferTarget::Remote { server, id } => {
                return self.remote_transfer_menu_items(server, id);
            }
            TransferTarget::Local(id) => id,
        };
        if !self.downloads.iter().any(|d| &d.infohash == id) {
            return Vec::new();
        }
        let (export, remove, delete) = (id.clone(), id.clone(), id.clone());
        vec![
            (
                "upload",
                tr("Export .torrent…").into(),
                Rc::new(move |this, w, cx| this.export_torrent(export.clone(), w, cx)),
            ),
            (
                "x",
                tr("Remove · Keep Files").into(),
                Rc::new(move |this, _, cx| {
                    this.send(
                        ServiceCommand::Remove {
                            id: remove.clone(),
                            delete_files: false,
                        },
                        cx,
                    )
                }),
            ),
            (
                "x",
                tr("Remove and Delete Files…").into(),
                Rc::new(move |this, w, cx| {
                    this.remote_ui.save_to.delete = None;
                    this.delete_transfer = Some(delete.clone());
                    this.focus_transfer_delete(w, cx);
                }),
            ),
        ]
    }

    /// One Downloads row, local or on another machine: name and actions,
    /// progress, state, rates, and error.
    pub(super) fn transfer_entry(
        &self,
        id: ElementId,
        figures: &RowFigures,
        actions: Div,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let complete = figures.verified == figures.total && figures.total > 0;
        let (state, color) = match figures.state {
            RowState::Checking => (tr("Checking files…"), t.accent),
            RowState::Downloading => (tr("Downloading"), t.accent),
            RowState::Paused if complete => (tr("Complete · sharing paused"), t.muted),
            RowState::Paused => (tr("Paused"), t.muted),
            RowState::Seeding => (tr("Sharing"), rgb(0x30b158)),
            RowState::Error => (tr("Transfer failed"), t.danger),
        };
        let (done, total) = if figures.state == RowState::Checking {
            (figures.checked, figures.checking_total)
        } else {
            (figures.verified, figures.total)
        };
        let progress = if total > 0 {
            (done as f64 / total as f64).clamp(0., 1.) as f32
        } else {
            0.
        };
        v_flex()
            .gap_2()
            .px_3()
            .py_2p5()
            .child(
                h_flex()
                    .gap_2()
                    .child(icon(
                        match figures.state {
                            RowState::Error => "circle-alert",
                            _ if complete => "share-2",
                            _ => "download",
                        },
                        18.,
                        color,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .font_weight(FontWeight::MEDIUM)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .a11y(
                                A11y::new(id, A11yRole::Row, &figures.name)
                                    .help(format!("{state} · {:.0}%", progress * 100.)),
                            )
                            .child(figures.name.clone()),
                    )
                    .child(actions.flex_none()),
            )
            .child(
                div()
                    .h(px(4.))
                    .w_full()
                    .rounded_full()
                    .bg(t.control_hover)
                    .child(
                        div()
                            .h_full()
                            .w(relative(progress))
                            .rounded_full()
                            .bg(color),
                    ),
            )
            .child(
                div()
                    .text_size(t.font(12.))
                    .text_color(t.muted)
                    .child(format!(
                        "{state} · {} of {} · {:.0}%",
                        format_bytes(done),
                        format_bytes(total),
                        progress * 100.
                    )),
            )
            .child(div().text_size(t.font(12.)).text_color(t.muted).child(trf(
                "Download {0}/s · Upload {1}/s · {2} uploaded · {3} peers",
                &[
                    &format_bytes(figures.download_bps),
                    &format_bytes(figures.upload_bps),
                    &format_bytes(figures.uploaded),
                    &figures.peers,
                ],
            )))
            .when_some(figures.error.clone(), |d, error| {
                d.child(
                    div()
                        .text_size(t.font(12.))
                        .text_color(t.danger)
                        .child(error),
                )
            })
            .into_any_element()
    }

    /// The "Remove and Delete Files…" waiting for an answer: this
    /// computer's, or one on another machine.
    pub(super) fn pending_transfer_delete(&self) -> Option<PendingDelete> {
        // A download that has gone since is no longer asked about.
        if let Some(download) = self
            .delete_transfer
            .as_ref()
            .and_then(|id| self.downloads.iter().find(|d| &d.infohash == id))
        {
            return Some(PendingDelete {
                name: download.name.clone(),
                files: download
                    .files
                    .iter()
                    .map(|file| file.path.display().to_string())
                    .collect(),
                changed: None,
                sending: false,
            });
        }
        let delete = self.remote_ui.save_to.delete.as_ref()?;
        let name = self
            .remote
            .machine_transfers(&self.store.data)
            .into_iter()
            .filter(|machine| machine.server_id == delete.server_id)
            .flat_map(|machine| machine.transfers)
            .find(|row| row.id == delete.id)
            .map_or_else(|| tr("This transfer").to_owned(), |row| row.name);
        Some(PendingDelete {
            name,
            files: delete.confirm.clone(),
            changed: delete.changed.clone(),
            sending: delete.sending,
        })
    }

    /// The deletion dialog's buttons, where focus is while it is open.
    pub(super) fn transfer_delete_buttons(&self, cx: &App) -> [FocusHandle; 2] {
        [TRANSFER_DELETE_CANCEL, TRANSFER_DELETE_CONFIRM]
            .map(|id| self.control_handle(&ElementId::from(id), cx))
    }

    /// Opens the deletion dialog with Cancel focused, so Enter is safe.
    pub(super) fn focus_transfer_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        self.search_menu = false;
        self.control_handle(&ElementId::from(TRANSFER_DELETE_CANCEL), cx)
            .focus(window);
        cx.notify();
    }

    /// Cancel, or Close while another machine has not answered yet; its
    /// answer then only reports a refusal.
    fn cancel_transfer_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_transfer = None;
        self.remote_ui.save_to.delete = None;
        self.focus.focus(window);
        cx.notify();
    }

    fn confirm_transfer_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Off the buttons, so a list another machine replaces is never
        // confirmed by the next Enter.
        self.focus.focus(window);
        if let Some(id) = self.delete_transfer.take() {
            self.send(
                ServiceCommand::Remove {
                    id,
                    delete_files: true,
                },
                cx,
            );
            return;
        }
        let Some(delete) = self.remote_ui.save_to.delete.as_mut() else {
            return;
        };
        if delete.sending {
            return;
        }
        let (server, id, confirm) = (
            delete.server_id.clone(),
            delete.id.clone(),
            delete.confirm.clone(),
        );
        // The row says Removing… until the server answers, even after Close,
        // so a new dialog for it cannot open in the meantime.
        let busy = &mut self.remote_ui.save_to.busy;
        if !super::remote_library_ui::start_row_command(
            busy,
            &server,
            &id,
            super::remote_library_ui::REMOVING,
        ) {
            return;
        }
        // The dialog stays, saying Deleting…, until the server answers.
        if let Some(delete) = self.remote_ui.save_to.delete.as_mut() {
            delete.sending = true;
        }
        self.remote
            .remove(&self.store.data, &server, &id, true, confirm);
        cx.notify();
    }

    /// Routed at the start of Flick::key so the dialog owns the keyboard:
    /// Escape cancels, Tab moves between its buttons, and Enter or Space
    /// presses the focused one.
    pub(super) fn handle_transfer_delete_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.pending_transfer_delete() else {
            return false;
        };
        cx.stop_propagation();
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_transfer_delete(window, cx),
            "tab" if !pending.sending => {
                let cancel = self.control_handle(&ElementId::from(TRANSFER_DELETE_CANCEL), cx);
                let confirm = self.control_handle(&ElementId::from(TRANSFER_DELETE_CONFIRM), cx);
                if window.focused(cx).as_ref() == Some(&cancel) {
                    confirm.focus(window);
                } else {
                    cancel.focus(window);
                }
                self.keyboard_nav = true;
                cx.notify();
            }
            _ => {}
        }
        true
    }

    /// "Delete these files?" over the window, listing exactly the files
    /// that will be deleted.
    pub(super) fn transfer_delete_dialog(
        &self,
        pending: &PendingDelete,
        motion: super::overlays_ui::DialogMotion,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let rows = pending
            .files
            .iter()
            .map(|file| div().min_w(px(0.)).child(file.clone()));
        let scroll = &self.overlays.transfer_files;
        let files = v_flex()
            .id("transfer-delete-files")
            .max_h(px(180.))
            .map(|files| {
                if matches!(motion, super::overlays_ui::DialogMotion::Closing(_)) {
                    // A closed copy fading out only draws: no scrolling and
                    // no hit area, with its rows where the list left them.
                    files.overflow_hidden().child(
                        v_flex()
                            .relative()
                            .top(scroll.offset().y)
                            .gap_1()
                            .children(rows),
                    )
                } else {
                    files
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .gap_1()
                        .children(rows)
                }
            })
            .overflow_x_hidden()
            .p_2()
            .rounded(px(t.radius))
            .bg(t.control)
            .text_size(t.font(12.));
        let mut body = vec![
            div()
                .text_color(t.muted)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(pending.name.clone())
                .into_any_element(),
        ];
        if let Some(message) = pending.changed.clone() {
            body.push(
                div()
                    .child(trf("{0} The list below is the current one.", &[&message]))
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .child(tr("The transfer stops and these files are permanently deleted. This cannot be undone."))
                .into_any_element(),
        );
        body.push(files.into_any_element());
        body.push(
            div()
                .text_size(t.font(12.))
                .text_color(t.muted)
                .child(tr("Other files and folders are kept."))
                .into_any_element(),
        );
        let actions = h_flex()
            .gap_2()
            .justify_end()
            .child(self.dialog_button(
                TRANSFER_DELETE_CANCEL,
                if pending.sending {
                    tr("Close")
                } else {
                    tr("Cancel")
                },
                false,
                motion,
                cx,
                |this, window, cx| this.cancel_transfer_delete(window, cx),
            ))
            // Red, not the accent: the safe choice is the one that looks chosen.
            .child(
                self.dialog_button(
                    TRANSFER_DELETE_CONFIRM,
                    if pending.sending {
                        tr("Deleting…")
                    } else {
                        tr("Delete Files")
                    },
                    false,
                    motion,
                    cx,
                    |this, window, cx| this.confirm_transfer_delete(window, cx),
                )
                .text_color(t.danger),
            );
        dialog(
            &t,
            "transfer-delete-overlay",
            tr("Delete Files?"),
            body,
            actions,
            motion,
        )
    }

    fn torrent_sheet(&self, torrent: &flick_torrent::ResolvedTorrent, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let total = torrent.files.iter().map(|file| file.length).sum::<u64>();
        let mut rows = self.torrent_save_to(cx).into_iter().collect::<Vec<_>>();
        rows.extend([row(
            &t,
            Some("magnet"),
            torrent.name.clone(),
            Some(
                trf(
                    "{0} files · {1} · choose what to download",
                    &[&torrent.files.len(), &format_bytes(total)],
                )
                .into(),
            ),
            div(),
        )
        .into_any_element()]);
        for file in &torrent.files {
            let index = file.index;
            let id = ElementId::from(("torrent-file", index));
            let el = h_flex()
                .id(id.clone())
                .relative()
                .gap_3()
                .px_3()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.bg(t.selection))
                .child(checkbox(&t, self.selected_files.contains(&index)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(file.relative_path.to_string_lossy().into_owned()),
                )
                .child(div().text_color(t.muted).child(format_bytes(file.length)))
                .a11y_click(
                    A11y::new(
                        id.clone(),
                        A11yRole::Toggle,
                        file.relative_path.to_string_lossy(),
                    )
                    .checked(self.selected_files.contains(&index))
                    .help(format_bytes(file.length))
                    .focus(self.control_handle(&id, cx)),
                    cx.listener(move |this, _, _, cx| {
                        if !this.selected_files.remove(&index) {
                            this.selected_files.insert(index);
                        }
                        cx.notify();
                    }),
                );
            rows.push(
                self.focusable(el, &id, None, t.radius, (-RING_INSET, -RING_INSET), cx)
                    .into_any_element(),
            );
        }
        rows.push(
            v_flex()
                .pb_3()
                .child(row(
                    &t,
                    Some("folder-open"),
                    if self.offers_save_to(crate::remote_client::Sheet::Torrent) {
                        tr("Folder")
                    } else {
                        tr("Save to")
                    },
                    None,
                    self.button(
                        "choose-destination",
                        None,
                        tr("Choose…"),
                        false,
                        cx,
                        |this, w, cx| this.choose_download_folder(w, cx),
                    ),
                ))
                .child(div().px_3().child(self.text_field(&self.folder_field, cx)))
                .into_any_element(),
        );
        v_flex()
            .child(section_title(&t, tr("New Download")))
            .child(group(&t, rows))
            .child(
                h_flex()
                    .mt_3()
                    .gap_2()
                    .justify_end()
                    .child(self.button(
                        "cancel-download",
                        None,
                        tr("Cancel"),
                        false,
                        cx,
                        |this, _, cx| {
                            this.pending_torrent = None;
                            cx.notify();
                        },
                    ))
                    .child(self.button(
                        "confirm-download",
                        Some("download"),
                        tr("Download Selected"),
                        true,
                        cx,
                        |this, _, cx| {
                            if this.selected_files.is_empty() {
                                this.error =
                                    Some(tr("Select at least one file to download.").into());
                                cx.notify();
                                return;
                            }
                            if let Some(torrent) = this.pending_torrent.take() {
                                this.remote_ui.save_to.torrent_input = None;
                                let mut files =
                                    this.selected_files.iter().copied().collect::<Vec<_>>();
                                files.sort_unstable();
                                this.send(
                                    ServiceCommand::Download {
                                        torrent,
                                        files,
                                        folder: this.download_folder.clone(),
                                    },
                                    cx,
                                );
                            }
                        },
                    )),
            )
    }
}

/// A context-menu item's action.
pub(super) type MenuAction = dyn Fn(&mut Flick, &mut Window, &mut Context<Flick>);
/// A context menu item: its icon, label, and action.
pub(super) type MenuItem = (&'static str, SharedString, Rc<MenuAction>);

/// Rows inside grouped lists draw their focus ring inside the group.
pub(super) const RING_INSET: f32 = 4.;

const TRANSFER_DELETE_CANCEL: &str = "transfer-delete-cancel";
const TRANSFER_DELETE_CONFIRM: &str = "transfer-delete-confirm";

/// A transfer deletion the dialog asks about.
#[derive(Clone, Debug)]
pub(super) struct PendingDelete {
    name: String,
    /// Exactly the files that will be deleted.
    files: Vec<String>,
    /// Why another machine asked again with a new list.
    changed: Option<String>,
    /// Sent to another machine and not answered yet.
    sending: bool,
}

/// Online search needs this many characters.
const MIN_ONLINE_QUERY: usize = 3;
/// The pinned error's words scroll past this height, about five lines.
const ERROR_DETAILS_MAX: f32 = 100.;

/// Whether a search is running once it was handed to the services, and
/// its failure when it never got there: a request that can't be sent ends
/// at once, failed, rather than searching forever.
fn submitted(sent: Result<(), String>) -> (bool, Option<String>) {
    match sent {
        Ok(()) => (true, None),
        Err(error) => (false, Some(error)),
    }
}

/// The search menu's online section for the typed text, or `None` while
/// it is too short to search. Editing the text clears the last search, so
/// what is left always belongs to this text.
fn search_menu_online<'a>(
    query: &str,
    searching: bool,
    results: Option<&'a flick_torrent::catalog::SearchResults>,
    error: Option<&str>,
) -> Option<Online<'a>> {
    if query.chars().count() < MIN_ONLINE_QUERY {
        return None;
    }
    let searched = searching || results.is_some() || error.is_some();
    Some(online_state(searched, searching, results, error))
}
/// Library matches listed under the search field.
const SEARCH_MENU_MATCHES: usize = 5;

fn search_menu_id(index: usize) -> ElementId {
    ElementId::from(("search-menu", index))
}

/// The search menu row an arrow key moves to from `current`, None meaning
/// the search field. Down from the field enters the first row; the last
/// row stays put.
pub(super) fn search_menu_step(current: Option<usize>, step: isize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match current {
        None if step > 0 => Some(0),
        None => None,
        Some(index) => index
            .checked_add_signed(step)
            .map(|next| next.min(count - 1)),
    }
}

fn search_pane_layout(content: Div) -> Stateful<Div> {
    v_flex()
        .id("video-search-scroll")
        .min_h(px(0.))
        .w_full()
        .overflow_y_scroll()
        .flex_none()
        .max_h(relative(0.45))
        // Intrinsic content must overflow the pane, never shrink to its viewport.
        .child(content.flex_none())
}

fn scroll_key_offset(key: &str, offset: Pixels, max: Pixels, viewport: Pixels) -> Option<Pixels> {
    let page = viewport * 0.9;
    Some(match key {
        "pageup" => (offset + page).min(px(0.)),
        "pagedown" => (offset - page).max(-max),
        "home" => px(0.),
        "end" => -max,
        _ => return None,
    })
}

/// Arrow-key movement within a card grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum GridStep {
    Left,
    Right,
    Up,
    Down,
}

impl GridStep {
    pub(super) fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "left" => Self::Left,
            "right" => Self::Right,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => return None,
        })
    }

    /// The card to focus from `index` in a row-major grid of `count` cards,
    /// or `None` to leave the grid. Down from a row above a shorter last row
    /// goes to the last card.
    pub(super) fn target(self, index: usize, cols: usize, count: usize) -> Option<usize> {
        let cols = cols.max(1);
        match self {
            Self::Left => index.checked_sub(1),
            Self::Right => Some(index + 1).filter(|next| *next < count),
            Self::Up => index.checked_sub(cols),
            Self::Down if index + cols < count => Some(index + cols),
            Self::Down if index / cols < count.saturating_sub(1) / cols => Some(count - 1),
            Self::Down => None,
        }
    }
}

/// Flick's app icon: a play glyph on a warm-to-violet gradient.
/// Flick's app icon, the firefly from `docs/brand/flick-app-icon.svg`, as
/// the Dock and the README show it.
fn app_icon(size: f32) -> Div {
    static ICON: std::sync::LazyLock<Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
        let svg = swap_red_blue(include_str!("../../../packages/brand/flick-app-icon.svg"));
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Svg,
            svg.into_bytes(),
        ))
    });
    div()
        .flex_none()
        .size(px(size))
        // The tile's corner radius in the drawing is 57 of 256.
        .rounded(px(size * 57. / 256.))
        .when(size > 24., |d| d.shadow_md())
        .child(img(ICON.clone()).size_full())
}

/// GPUI 0.2.2 converts PNG and JPEG frames from RGBA to BGRA for drawing,
/// but not SVG ones, so an SVG image shows with red and blue exchanged.
/// Exchanging them in the drawing's `#rrggbb` colors first cancels that out.
fn swap_red_blue(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find('#') {
        out.push_str(&rest[..at]);
        out.push('#');
        match rest.get(at + 1..at + 7) {
            Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
                out.push_str(&hex[4..6]);
                out.push_str(&hex[2..4]);
                out.push_str(&hex[0..2]);
                rest = &rest[at + 7..];
            }
            _ => rest = &rest[at + 1..],
        }
    }
    out.push_str(rest);
    out
}

/// Column count and card width that fill `width` with cards at least `min` wide.
pub(super) fn columns(width: f32, min: f32, gap: f32) -> (usize, f32) {
    let cols = ((width + gap) / (min + gap)).floor().max(1.) as usize;
    (
        cols,
        ((width - gap * (cols as f32 - 1.)) / cols as f32).floor(),
    )
}

pub(super) fn card_grid(cards: Vec<AnyElement>, cols: usize, gap: f32) -> Div {
    let mut grid = v_flex().gap(px(gap + 6.));
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        grid = grid.child(
            h_flex()
                .items_start()
                .gap(px(gap))
                .children(cards.by_ref().take(cols)),
        );
    }
    grid
}

/// Where an online result comes from and how it downloads.
pub(super) fn result_detail(result: &flick_torrent::catalog::SearchResult) -> String {
    if result.archive_id.is_some() {
        trf(
            "{0} · Downloads over HTTPS · choose files first",
            &[&result.source],
        )
    } else if result.torrent_url.is_some() {
        trf(
            "{0} · File sizes are shown before downloading",
            &[&result.source],
        )
    } else {
        trf(
            "{0} · {1} · {2} seeders",
            &[
                &result.source,
                &format_bytes(result.size_bytes),
                &result.seeders,
            ],
        )
    }
}

/// A magnet link or a bare 40-character infohash.
pub(super) fn is_torrent_link(text: &str) -> bool {
    text.starts_with("magnet:") || (text.len() == 40 && text.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A full-page empty, waiting, or unavailable state: an icon, what's going
/// on, and what to do about it. Add its ways out with [`empty_actions`].
pub(super) fn empty_state(
    t: &Theme,
    name: &'static str,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    empty_state_with(
        t,
        icon(name, 40., t.muted).into_any_element(),
        title,
        detail,
    )
}

/// An empty state whose icon slot holds `glyph`, such as a spinner. The
/// slot keeps its 40 pt size, so nothing moves when the glyph changes.
fn empty_state_with(
    t: &Theme,
    glyph: AnyElement,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    v_flex()
        .items_center()
        .gap_2()
        .py_12()
        .text_center()
        .child(
            div()
                .flex_none()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .mt_1()
                .max_w(px(420.))
                .text_size(t.font(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(380.))
                .text_color(t.muted)
                .child(detail.into()),
        )
}

/// The ways out of an empty state, centered under its text.
fn empty_actions(buttons: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    h_flex()
        .mt_3()
        .gap_2()
        .flex_wrap()
        .justify_center()
        .children(buttons)
}

/// Why this computer's downloads are unavailable, as a sentence, without
/// the "Downloads are unavailable" the heading or notice already says.
fn unavailable_reason(message: &str) -> String {
    let message = message.trim();
    let message = [
        "Downloads are unavailable:",
        "Downloads are unavailable.",
        "Downloads unavailable:",
    ]
    .iter()
    .find_map(|prefix| message.strip_prefix(prefix))
    .unwrap_or(message)
    .trim();
    if message == "startup timed out." {
        return tr("Startup timed out.").to_owned();
    }
    let mut chars = message.chars();
    let sentence = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
        None => tr("The transfer service didn't start").to_owned(),
    };
    if sentence.ends_with(['.', '!', '?', '。', '！', '？']) {
        sentence
    } else {
        format!("{sentence}.")
    }
}

/// What to do besides Retry, only when the failure says: folder access
/// for a permissions error. A timeout or a crash just gets Retry.
fn unavailable_hint(message: &str) -> Option<&'static str> {
    const ACCESS: [&str; 6] = [
        "permission",
        "denied",
        "not permitted",
        "read-only",
        "access",
        "os error 13",
    ];
    let message = message.to_lowercase();
    ACCESS
        .iter()
        .any(|word| message.contains(word))
        .then_some(tr(
            "Check that Flick can read and write its download and data folders, then retry.",
        ))
}

/// The banner a service event's error raises, if any. A failed startup
/// turns away every command after it (a magnet, a share, the rest) with
/// its own message, and the unavailable state already says that, with
/// Retry, so those don't repeat it.
///
/// `retry` is the reason a running retry was chosen for: a command sent
/// before Retry is rejected with that reason, and its event can arrive
/// after the state already says Checking.
fn event_banner(
    event: &ServiceEvent,
    availability: &crate::services::TransferAvailability,
    retry: Option<&str>,
) -> Option<String> {
    let error = match event {
        ServiceEvent::Resolved(Err(error))
        | ServiceEvent::Shared(Err(error))
        | ServiceEvent::Error(error) => error,
        _ => return None,
    };
    let repeat = repeats_unavailable(availability, error)
        || retry.is_some_and(|reason| reason.trim() == error.trim());
    (!repeat).then(|| error.clone())
}

/// Whether `error` only repeats why downloads are unavailable.
fn repeats_unavailable(availability: &crate::services::TransferAvailability, error: &str) -> bool {
    matches!(
        availability,
        crate::services::TransferAvailability::Unavailable { message, .. }
            if message.trim() == error.trim()
    )
}

/// The detail under "Downloads are unavailable": the reason, and folder
/// advice when the reason is about access.
fn unavailable_text(message: &str) -> String {
    match unavailable_hint(message) {
        Some(hint) => format!("{} {hint}", unavailable_reason(message)),
        None => unavailable_reason(message),
    }
}

/// A notice's whole line: what's wrong, why, and any folder advice.
fn unavailable_notice(message: &str) -> String {
    trf(
        "Downloads are unavailable. {0}",
        &[&unavailable_text(message)],
    )
}

/// "Adding files from Holiday 2024…".
fn adding_label(folder: Option<&str>) -> String {
    match folder {
        Some(folder) => trf("Adding files from {0}…", &[&folder]),
        None => tr("Adding files…").into(),
    }
}

pub(super) fn checkbox(t: &Theme, checked: bool) -> Div {
    let (size, radius) = t.spec.checkbox;
    // Kumo and Geist fill a checked box with the text color; the others
    // with the accent.
    let (fill, mark) = match t.style {
        Style::Cloudflare | Style::Vercel => (t.text, t.window),
        _ => (t.accent, t.on_accent),
    };
    let outline = if t.style.is_company() {
        crate::theme::mix(t.border, t.text, 0.2)
    } else {
        t.muted
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(radius))
        .when(checked, |d| d.bg(fill))
        .when(!checked, |d| {
            d.border_1()
                .border_color(outline)
                .when(t.style.is_company(), |d| d.bg(t.control))
        })
        .when(checked, |d| d.child(icon("check", size - 4., mark)))
}

/// A Downloads row's state, for local and remote transfers alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowState {
    Checking,
    Downloading,
    Paused,
    Seeding,
    Error,
}

/// What a Downloads row shows, from a local snapshot or a server's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RowFigures {
    pub(super) name: String,
    pub(super) state: RowState,
    pub(super) verified: u64,
    pub(super) total: u64,
    pub(super) checked: u64,
    pub(super) checking_total: u64,
    pub(super) uploaded: u64,
    pub(super) peers: u32,
    pub(super) download_bps: u64,
    pub(super) upload_bps: u64,
    pub(super) error: Option<String>,
}

impl RowFigures {
    pub(super) fn local(download: &flick_torrent::TransferSnapshot) -> Self {
        use flick_torrent::TransferState;
        Self {
            name: download.name.clone(),
            state: match download.state {
                TransferState::Checking => RowState::Checking,
                TransferState::Downloading => RowState::Downloading,
                TransferState::Paused => RowState::Paused,
                TransferState::Seeding => RowState::Seeding,
                TransferState::Error => RowState::Error,
            },
            verified: download.verified_bytes,
            total: download.total_bytes,
            checked: download.checked_bytes,
            checking_total: download.checking_total_bytes,
            uploaded: download.uploaded_bytes,
            peers: download.peers,
            download_bps: download.download_bytes_per_second,
            upload_bps: download.upload_bytes_per_second,
            error: download.error.clone(),
        }
    }

    pub(super) fn remote(row: &flick_remote::protocol::TransferRow) -> Self {
        use flick_remote::protocol::TransferPhase;
        Self {
            name: row.name.clone(),
            state: match row.phase {
                TransferPhase::Checking => RowState::Checking,
                TransferPhase::Downloading => RowState::Downloading,
                TransferPhase::Paused => RowState::Paused,
                TransferPhase::Seeding => RowState::Seeding,
                TransferPhase::Error => RowState::Error,
            },
            verified: row.verified_bytes,
            total: row.total_bytes,
            checked: row.checked_bytes,
            checking_total: row.checking_total_bytes,
            uploaded: row.uploaded_bytes,
            peers: row.peers,
            download_bps: row.download_bps,
            upload_bps: row.upload_bps,
            error: row.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn imports_report_what_they_added_or_that_nothing_was_found() {
        use super::ImportOutcome;
        let folder = || Some("Holiday 2024".to_owned());
        assert_eq!(
            ImportOutcome::of(12, 12, folder(), 0, 0),
            ImportOutcome::Added(12)
        );
        assert_eq!(
            ImportOutcome::of(12, 12, folder(), 0, 0)
                .status()
                .as_deref(),
            Some("Added 12 files")
        );
        assert_eq!(
            ImportOutcome::Added(1).status().as_deref(),
            Some("Added 1 file")
        );
        // Found, but every one was already there.
        assert_eq!(
            ImportOutcome::of(3, 0, folder(), 0, 0),
            ImportOutcome::AlreadyAdded
        );
        // A folder with no videos says so, by name.
        let empty = ImportOutcome::of(0, 0, folder(), 0, 0);
        assert_eq!(
            empty.status().as_deref(),
            Some("No supported media in Holiday 2024")
        );
        assert_eq!(
            ImportOutcome::of(0, 0, None, 0, 0).status().as_deref(),
            Some("No supported media found")
        );
        // Errors and torrents speak for themselves.
        assert_eq!(
            ImportOutcome::of(0, 0, folder(), 1, 0),
            ImportOutcome::Quiet
        );
        assert_eq!(ImportOutcome::of(0, 0, None, 0, 2), ImportOutcome::Quiet);
        assert_eq!(ImportOutcome::Quiet.status(), None);
    }

    #[test]
    fn overlapping_imports_stay_running_until_the_last_one_finishes() {
        use super::Import;
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut import = Import::default();
        assert!(import.start(Some("Movies".into()), t0));
        assert!(import.running());
        // A second import joins; neither folder is named any more.
        assert!(!import.start(Some("Shows".into()), t0 + Duration::from_millis(50)));
        assert_eq!(
            import,
            Import::Running {
                since: t0,
                jobs: 2,
                folder: None
            }
        );
        assert!(!import.finish());
        assert!(import.running());
        assert!(import.finish());
        assert_eq!(import, Import::Idle);
        // Starting again after "nothing found" replaces it.
        import = Import::NothingFound {
            folder: None,
            revision: 0,
            page: super::Page::Home,
        };
        assert!(import.start(None, t0));
        assert!(import.running());
    }

    #[test]
    fn nothing_found_clears_when_the_lists_change_or_the_page_is_left() {
        use super::{Import, ImportShown, Page};
        let found = Import::NothingFound {
            folder: Some("Holiday 2024".into()),
            revision: 7,
            page: Page::Home,
        };
        assert_eq!(found.current(7, Page::Home), &found);
        // The library or the recent list changed: the store's revision moved.
        assert_eq!(found.current(8, Page::Home), &Import::Idle);
        // Seen from another page (Downloads opened by an event).
        assert_eq!(found.current(7, Page::Downloads), &Import::Idle);
        // Choosing another page clears it for good, so coming back to the
        // welcome screen or the empty library doesn't bring it back.
        let mut left = found.clone();
        left.left_page();
        assert_eq!(left, Import::Idle);
        let mut running = Import::default();
        running.start(None, std::time::Instant::now());
        running.left_page();
        assert!(running.running(), "leaving a page doesn't stop an import");
        // Drawn as found only once any spinner's minimum is over.
        assert_eq!(
            ImportShown::of(found.current(7, Page::Home), "Adding files…", true),
            ImportShown::Running {
                label: "Adding files…".into(),
                indicator: true,
                ended: true,
            }
        );
        assert_eq!(
            ImportShown::of(found.current(7, Page::Home), "Adding files…", false),
            ImportShown::NothingFound(Some("Holiday 2024".into()))
        );
    }

    #[test]
    fn imports_started_from_other_pages_report_there() {
        use super::{ImportShown, Page, draws_import, import_notice_text};
        let running = |indicator| ImportShown::Running {
            label: "Adding files from Holiday 2024…".into(),
            indicator,
            ended: false,
        };
        let found = ImportShown::NothingFound(Some("Holiday 2024".into()));
        // An empty library: Home and All Videos draw the import themselves.
        for page in [Page::Home, Page::Videos] {
            assert!(draws_import(page, true, true, true));
            assert_eq!(import_notice_text(running(true), true, false), None);
            // With videos, they leave it to the notice.
            assert!(!draws_import(page, false, false, false));
        }
        // Empty Shows draws the running import instead of "No shows yet";
        // Shows with shows (or searching) leaves it to the notice.
        assert!(draws_import(Page::Shows, true, true, true));
        assert!(!draws_import(Page::Shows, false, false, false));
        // History, Downloads, and Settings always get the notice, even with
        // an empty library: progress once the delay passes, then the result.
        for page in [Page::History, Page::Downloads, Page::Settings] {
            let draws = draws_import(page, true, true, true);
            assert!(!draws, "{page:?}");
            assert_eq!(import_notice_text(running(false), draws, false), None);
            assert_eq!(
                import_notice_text(running(true), draws, false),
                Some(("Adding files from Holiday 2024…".into(), false))
            );
            assert_eq!(
                import_notice_text(found.clone(), draws, true),
                Some(("No supported media in Holiday 2024".into(), true))
            );
        }
        assert_eq!(import_notice_text(ImportShown::Idle, false, false), None);
        // An import the welcome screen showed adds videos: Home no longer
        // draws the import, but the ended import's minimum doesn't put a
        // notice over the new videos. One the notice showed keeps it.
        let ended = ImportShown::Running {
            label: "Adding files from Holiday 2024…".into(),
            indicator: true,
            ended: true,
        };
        assert_eq!(import_notice_text(ended.clone(), false, false), None);
        assert_eq!(
            import_notice_text(ended, false, true),
            Some(("Adding files from Holiday 2024…".into(), false))
        );
    }

    #[test]
    fn downloads_never_look_empty_while_restoring_or_unavailable() {
        use super::DownloadsEmpty;
        use crate::services::TransferAvailability;
        assert_eq!(
            DownloadsEmpty::of(&TransferAvailability::Checking, false, None),
            DownloadsEmpty::Restoring
        );
        // A restart goes back to checking even after transfers were known.
        assert_eq!(
            DownloadsEmpty::of(&TransferAvailability::Checking, true, None),
            DownloadsEmpty::Restoring
        );
        // Started, but the saved list hasn't arrived.
        assert_eq!(
            DownloadsEmpty::of(&TransferAvailability::Ready, false, None),
            DownloadsEmpty::Restoring
        );
        assert_eq!(
            DownloadsEmpty::of(&TransferAvailability::Ready, true, None),
            DownloadsEmpty::Empty
        );
        let unavailable = TransferAvailability::Unavailable {
            message: "The download folder is not readable".into(),
            roots: Vec::new(),
            roots_complete: false,
        };
        let failed = DownloadsEmpty::Unavailable {
            message: "The download folder is not readable".into(),
            retrying: false,
        };
        assert_eq!(DownloadsEmpty::of(&unavailable, false, None), failed);
        // Retry keeps the unavailable state while it checks, then settles.
        let retrying = DownloadsEmpty::Unavailable {
            message: "Old reason".into(),
            retrying: true,
        };
        for (availability, known) in [
            (TransferAvailability::Checking, false),
            (TransferAvailability::Ready, false),
        ] {
            assert_eq!(
                DownloadsEmpty::of(&availability, known, Some("Old reason")),
                retrying
            );
        }
        assert_eq!(
            DownloadsEmpty::of(&TransferAvailability::Ready, true, Some("Old reason")),
            DownloadsEmpty::Empty
        );
        assert_eq!(
            DownloadsEmpty::of(&unavailable, false, Some("Old reason")),
            failed
        );
    }

    /// With other machines paired, this computer's section line comes from
    /// the same state, timing applied: blank under the delay, "Checking
    /// saved downloads…" after it and for its minimum, nothing while
    /// unavailable (the notice says why), and "No transfers" only when
    /// there are none.
    #[test]
    fn downloads_states_with_machines_paired() {
        use super::{DownloadsEmpty, DownloadsView, downloads_view};
        let restoring = DownloadsEmpty::Restoring;
        // Under the delay: the space is kept, blank.
        assert_eq!(
            downloads_view(&restoring, false, false, None),
            DownloadsView::Reserved
        );
        assert_eq!(
            downloads_view(&restoring, false, true, Some(&restoring)),
            DownloadsView::Restoring
        );
        // Restored quickly: straight to the result, no spinner flash.
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, false, false, Some(&restoring)),
            DownloadsView::Empty
        );
        // Restored after the indicator showed: it stays its minimum.
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, false, true, Some(&restoring)),
            DownloadsView::Restoring
        );
        let failed = DownloadsEmpty::Unavailable {
            message: "Startup timed out".into(),
            retrying: false,
        };
        assert_eq!(
            downloads_view(&failed, false, false, Some(&restoring)),
            DownloadsView::Unavailable {
                message: "Startup timed out".into(),
                retrying: false,
                spinner: false
            }
        );
        // A retry keeps the Retry button in place: "Retrying…" at once, the
        // spinner after the delay.
        let retrying = DownloadsEmpty::Unavailable {
            message: "Startup timed out".into(),
            retrying: true,
        };
        assert_eq!(
            downloads_view(&retrying, false, false, Some(&retrying)),
            DownloadsView::Unavailable {
                message: "Startup timed out".into(),
                retrying: true,
                spinner: false
            }
        );
        assert_eq!(
            downloads_view(&retrying, false, true, Some(&retrying)),
            DownloadsView::Unavailable {
                message: "Startup timed out".into(),
                retrying: true,
                spinner: true
            }
        );
    }

    #[test]
    fn unavailable_downloads_say_why_and_advise_only_what_fits() {
        use super::{unavailable_notice, unavailable_text};
        // A timeout isn't a permissions problem: the reason, then Retry.
        assert_eq!(
            unavailable_text("Downloads are unavailable: startup timed out."),
            "Startup timed out."
        );
        assert_eq!(
            unavailable_notice("Downloads are unavailable: startup timed out."),
            "Downloads are unavailable. Startup timed out."
        );
        assert_eq!(
            unavailable_text("Downloads shut down during startup."),
            "Downloads shut down during startup."
        );
        // Access errors get folder advice.
        let denied = unavailable_text(
            "Downloads are unavailable: Create /Volumes/Media/Flick: Permission denied (os error 13)",
        );
        assert!(
            denied.starts_with("Create /Volumes/Media/Flick: Permission denied (os error 13). ")
        );
        assert!(denied.ends_with("download and data folders, then retry."));
        // Neither names a button that isn't there.
        assert!(!denied.contains("Retry downloads"));
        assert_eq!(unavailable_text(""), "The transfer service didn't start.");
    }

    #[test]
    fn a_failed_startup_is_reported_once() {
        use super::repeats_unavailable;
        use crate::services::TransferAvailability;
        let message = "Downloads are unavailable: startup timed out.";
        let unavailable = TransferAvailability::Unavailable {
            message: message.into(),
            roots: Vec::new(),
            roots_complete: false,
        };
        // The service sends the failure as an error too, then once more for
        // each command it turns away: the unavailable state covers them.
        assert!(repeats_unavailable(&unavailable, message));
        // Anything else is still an error worth a banner.
        assert!(!repeats_unavailable(
            &unavailable,
            "Could not add Holiday 2024"
        ));
        assert!(!repeats_unavailable(&TransferAvailability::Ready, message));
    }

    #[test]
    fn a_wait_asks_for_one_redraw_when_it_next_changes() {
        use super::Wait;
        use std::time::Instant;
        let mut wait = Wait::default();
        // Idle: nothing to wait for.
        assert_eq!(wait.arm(Instant::now()), None);
        assert!(!wait.update(true));
        let now = Instant::now();
        let first = wait.arm(now).expect("the delay's end");
        assert!(first <= crate::motion::LOADING_DELAY + std::time::Duration::from_millis(5));
        // Asking again before it fires sets no second timer.
        assert_eq!(wait.arm(now), None);
        // Fast work ends under the delay: nothing more to draw.
        assert!(!wait.update(false));
        assert_eq!(wait.arm(Instant::now()), None);
    }

    /// The redraw comes from the instants the delay itself recorded, so it
    /// never lands before the change, and one already due waits a few
    /// milliseconds instead of firing at once, over and over.
    #[test]
    fn a_wait_redraws_after_its_change_and_never_at_once() {
        use super::{REDRAW_SLACK, Wait};
        use crate::motion::LOADING_DELAY;
        use std::time::{Duration, Instant};
        let mut wait = Wait::default();
        let before = Instant::now();
        assert!(!wait.update(true));
        let after = Instant::now();
        let delay = wait.arm(after).expect("the delay's end");
        assert!(after + delay >= before + LOADING_DELAY + REDRAW_SLACK);
        assert!(after + delay <= after + LOADING_DELAY + REDRAW_SLACK);
        // Drawn late, past the change: the floor, never zero.
        let late = after + Duration::from_secs(1);
        let mut wait = Wait {
            armed: None,
            ..wait
        };
        assert_eq!(wait.arm(late), Some(REDRAW_SLACK));
        assert!(REDRAW_SLACK > Duration::ZERO);
        // Asked again before that fires: no second timer.
        assert_eq!(wait.arm(late), None);
        assert_eq!(wait.arm(late + REDRAW_SLACK / 2), None);
        // Once it fired and the change is still due: the floor again.
        assert_eq!(wait.arm(late + REDRAW_SLACK), Some(REDRAW_SLACK));
    }

    /// A magnet or a share turned away by a failed startup comes back with
    /// the startup's own message, which the unavailable state already
    /// shows with Retry: no banner repeats it.
    #[test]
    fn rejected_commands_dont_repeat_why_downloads_are_unavailable() {
        use super::event_banner;
        use crate::services::{Event, TransferAvailability};
        let message = "Downloads are unavailable: startup timed out.";
        let unavailable = TransferAvailability::Unavailable {
            message: message.into(),
            roots: Vec::new(),
            roots_complete: false,
        };
        for event in [
            Event::Resolved(Err(message.into())),
            Event::Shared(Err(message.into())),
            Event::Error(message.into()),
            // The same text with a trailing newline is still a repeat.
            Event::Shared(Err(format!("{message}\n"))),
        ] {
            assert_eq!(event_banner(&event, &unavailable, None), None);
            // A rejection queued before Retry, arriving while it checks.
            assert_eq!(
                event_banner(&event, &TransferAvailability::Checking, Some(message)),
                None
            );
        }
        // Their own failures still get the banner.
        assert_eq!(
            event_banner(
                &Event::Resolved(Err("Not a magnet link".into())),
                &unavailable,
                None
            ),
            Some("Not a magnet link".into())
        );
        assert_eq!(
            event_banner(
                &Event::Shared(Err("Nothing to share".into())),
                &unavailable,
                None
            ),
            Some("Nothing to share".into())
        );
        // With downloads available, nothing is a repeat.
        assert_eq!(
            event_banner(
                &Event::Resolved(Err(message.into())),
                &TransferAvailability::Ready,
                None
            ),
            Some(message.into())
        );
        assert_eq!(
            event_banner(&Event::ResolveCancelled, &unavailable, None),
            None
        );
    }

    /// Only a layout that draws this computer's check records it: link rows
    /// with no paired machine draw no check, so none is held afterward.
    #[test]
    fn only_a_layout_that_draws_the_check_holds_it() {
        use super::draws_local_check;
        // Nothing else on the page: the empty state draws it.
        assert!(draws_local_check(true, false, true));
        // Paired machines and no local rows: the line under this computer.
        assert!(draws_local_check(false, true, true));
        // Link rows, nothing paired: no check is drawn.
        assert!(!draws_local_check(false, false, true));
        // Local rows: they show instead of a check.
        assert!(!draws_local_check(false, true, false));
    }

    /// A settled check replaces the indicator at once, even inside its
    /// minimum: a failure with its current reason and Retry, or transfers
    /// to list. Only an empty answer waits the minimum out.
    #[test]
    fn a_settled_check_replaces_the_indicator_at_once() {
        use super::{DownloadsEmpty, DownloadsView, downloads_view};
        let restoring = DownloadsEmpty::Restoring;
        let retrying = DownloadsEmpty::Unavailable {
            message: "Old reason".into(),
            retrying: true,
        };
        let failed = DownloadsEmpty::Unavailable {
            message: "New reason".into(),
            retrying: false,
        };
        let settled_failure = DownloadsView::Unavailable {
            message: "New reason".into(),
            retrying: false,
            spinner: false,
        };
        // A failed check, or a failed retry, shows the failure, its current
        // reason, and Retry right away, rows or not.
        for last in [&restoring, &retrying] {
            for rows in [false, true] {
                assert_eq!(
                    downloads_view(&failed, rows, true, Some(last)),
                    settled_failure,
                    "{last:?}"
                );
            }
        }
        // A retry that brings transfers back drops the notice above them.
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, true, true, Some(&retrying)),
            DownloadsView::Empty
        );
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, true, true, Some(&restoring)),
            DownloadsView::Empty
        );
        // So does one that worked with nothing to list: downloads are back.
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, false, true, Some(&retrying)),
            DownloadsView::Empty
        );
        // An empty answer to a first check keeps the indicator its minimum.
        assert_eq!(
            downloads_view(&DownloadsEmpty::Empty, false, true, Some(&restoring)),
            DownloadsView::Restoring
        );
    }

    /// The last import that found nothing says so on the page it finished
    /// on, even with videos in the library.
    #[test]
    fn an_import_that_finds_nothing_says_so_whatever_the_library_holds() {
        use super::{
            Import, ImportOutcome, ImportShown, Page, draws_import, home_draws_empty,
            import_notice_text,
        };
        let folder = || Some("Holiday 2024".to_owned());
        let label = "Adding files from Holiday 2024…";
        let nothing = || ImportOutcome::NothingFound { folder: folder() };
        let mut import = Import::default();
        import.start(folder(), std::time::Instant::now());
        assert_eq!(import.finish_with(nothing(), 9, Page::Home), None);
        assert_eq!(
            import,
            Import::NothingFound {
                folder: folder(),
                revision: 9,
                page: Page::Home
            }
        );
        // Home with videos leaves the import to the notice, which says so,
        // with Choose Another Folder.
        let home_empty = home_draws_empty(false, false, true);
        assert!(!draws_import(Page::Home, home_empty, false, false));
        let shown = ImportShown::of(import.current(9, Page::Home), label, false);
        assert_eq!(
            import_notice_text(shown, false, false),
            Some(("No supported media in Holiday 2024".into(), true))
        );
        // Shows with only movies draws it in place of "No shows yet", and
        // goes back to "No shows yet" only once the user leaves.
        let mut import = Import::default();
        import.start(folder(), std::time::Instant::now());
        import.finish_with(nothing(), 9, Page::Shows);
        assert!(draws_import(Page::Shows, false, false, true));
        assert_eq!(
            ImportShown::of(import.current(9, Page::Shows), label, false),
            ImportShown::NothingFound(folder())
        );
        import.left_page();
        assert_eq!(
            ImportShown::of(import.current(9, Page::Shows), label, false),
            ImportShown::Idle
        );
        // An import that isn't the last keeps the others running.
        let mut import = Import::default();
        import.start(folder(), std::time::Instant::now());
        import.start(None, std::time::Instant::now());
        assert!(import.finish_with(nothing(), 9, Page::Home).is_some());
        assert!(import.running());
        // What an import added shows in the library.
        assert_eq!(
            import.finish_with(ImportOutcome::Added(3), 9, Page::Home),
            Some("Added 3 files".into())
        );
        assert_eq!(import, Import::Idle);
    }

    /// Home with a paired server and no local videos lists the remote
    /// libraries, not the empty library, so the notice shows the import.
    #[test]
    fn paired_home_shows_the_import_in_its_notice() {
        use super::{ImportShown, Page, draws_import, home_draws_empty, import_notice_text};
        let paired = home_draws_empty(true, true, false);
        assert!(!paired);
        assert!(!draws_import(Page::Home, paired, true, true));
        let running = ImportShown::Running {
            label: "Adding files from Holiday 2024…".into(),
            indicator: true,
            ended: false,
        };
        assert_eq!(
            import_notice_text(running, false, false),
            Some(("Adding files from Holiday 2024…".into(), false))
        );
        assert_eq!(
            import_notice_text(ImportShown::NothingFound(None), false, true),
            Some(("No supported media found".into(), true))
        );
        // Unpaired, the empty Home draws the import itself, and so does a
        // Home whose videos all lack a title to list.
        assert!(home_draws_empty(true, false, false));
        assert!(home_draws_empty(false, true, false));
        assert!(!home_draws_empty(false, true, true));
    }

    /// Pages that change without `show_page` (GNOME's Find shortcut, a
    /// link opening Downloads) still end "nothing found".
    #[test]
    fn nothing_found_ends_on_every_page_change() {
        use super::{Import, Page, change_page};
        let found = |page| Import::NothingFound {
            folder: None,
            revision: 3,
            page,
        };
        // GNOME's Find moves Videos to Home; coming back finds nothing.
        let (mut page, mut import) = (Page::Videos, found(Page::Videos));
        change_page(&mut page, &mut import, Page::Home);
        assert_eq!((page, &import), (Page::Home, &Import::Idle));
        change_page(&mut page, &mut import, Page::Videos);
        assert_eq!(import.current(3, page), &Import::Idle);
        // A link opens Downloads from Settings.
        let (mut page, mut import) = (Page::Settings, found(Page::Settings));
        change_page(&mut page, &mut import, Page::Downloads);
        assert_eq!(import, Import::Idle);
        // Staying on the page keeps it.
        let (mut page, mut import) = (Page::Home, found(Page::Home));
        change_page(&mut page, &mut import, Page::Home);
        assert_eq!(import, found(Page::Home));
        // And every page change goes through `change_page`.
        let assignment = concat!(".pa", "ge = ");
        // `page` is private to `ui`, so only it and its modules can set it.
        for (file, source) in [
            ("ui.rs", include_str!("ui.rs")),
            ("chrome_ui.rs", include_str!("chrome_ui.rs")),
            ("fetch_ui.rs", include_str!("fetch_ui.rs")),
            ("library_files_ui.rs", include_str!("library_files_ui.rs")),
            ("library_ui.rs", include_str!("library_ui.rs")),
            ("onboarding_ui.rs", include_str!("onboarding_ui.rs")),
            ("palette_ui.rs", include_str!("palette_ui.rs")),
            ("pip_ui.rs", include_str!("pip_ui.rs")),
            ("player_ui.rs", include_str!("player_ui.rs")),
            ("remote_library_ui.rs", include_str!("remote_library_ui.rs")),
            ("settings_ui.rs", include_str!("settings_ui.rs")),
        ] {
            assert!(
                !source.contains(assignment),
                "{file} sets the page directly; use set_page"
            );
        }
    }

    /// The welcome screen draws the import itself, so it puts the notice
    /// down. An import that ends there doesn't flash a notice over the
    /// videos it brings.
    #[test]
    fn the_welcome_screen_puts_the_import_notice_down() {
        use super::{ImportShown, import_notice_frame};
        let up = std::cell::Cell::new(false);
        let running = ImportShown::Running {
            label: "Adding files…".into(),
            indicator: true,
            ended: false,
        };
        let ended = ImportShown::Running {
            label: "Adding files…".into(),
            indicator: true,
            ended: true,
        };
        // Up on Settings while the import runs.
        assert!(import_notice_frame(running, false, &up).is_some());
        assert!(up.get());
        // Then the welcome screen draws it, and the notice is down.
        assert_eq!(import_notice_frame(ended.clone(), true, &up), None);
        assert!(!up.get());
        // Videos arrive: Home lists them, with no notice over them.
        assert_eq!(import_notice_frame(ended.clone(), false, &up), None);
        // Had the notice stayed up, it would have kept its minimum there.
        up.set(true);
        assert!(import_notice_frame(ended, false, &up).is_some());
    }

    #[test]
    fn app_icon_colors_are_swapped_for_gpui() {
        assert_eq!(
            super::swap_red_blue(r##"<rect fill="#27132F"/><circle fill="#FFB627"/> url(#tile)"##),
            r##"<rect fill="#2F1327"/><circle fill="#27B6FF"/> url(#tile)"##
        );
        let svg = super::swap_red_blue(include_str!("../../../packages/brand/flick-app-icon.svg"));
        assert!(svg.contains("#2F1327") && svg.contains("url(#tile)"));
    }

    use super::{
        CardActions, FocusSlot, GridStep, LibraryUiState, Online, POSTER_CACHE_CAPACITY, PosterLru,
        Style, Theme, VideoFilter, action_id, card_actions, card_tab_target, first_visible_row,
        grid_row_range, more_menu, more_revealed, online_state, poster_more_glass, reveal_on_hover,
        scroll_key_offset, search_menu_online, search_menu_step, submitted, tab_target,
        validate_library_files, video_id,
    };
    use gpui::{Styled, div};

    #[test]
    fn the_search_menu_shows_one_online_state_at_a_time() {
        use flick_torrent::catalog::SearchResults;
        let empty = SearchResults {
            items: Vec::new(),
            unavailable: Vec::new(),
        };
        // Too short to search: says so.
        assert!(search_menu_online("ab", false, None, None).is_none());
        // Not searched yet: offers to.
        assert!(matches!(
            search_menu_online("abc", false, None, None),
            Some(Online::Offer)
        ));
        // Running with an empty partial answer: searching only, never
        // "No videos found" beside "Still searching…".
        assert!(matches!(
            search_menu_online("abc", true, Some(&empty), None),
            Some(Online::Searching([]))
        ));
        // Finished empty: nothing found, and no longer searching.
        assert!(matches!(
            search_menu_online("abc", false, Some(&empty), None),
            Some(Online::NoResults)
        ));
        // Failed: the reason, with Try Again.
        assert!(matches!(
            search_menu_online("abc", false, None, Some("offline")),
            Some(Online::Failed(reason)) if reason == "offline"
        ));
    }

    #[test]
    fn a_failed_search_submit_ends_searching() {
        let (searching, error) = submitted(Err(
            "Downloads are unavailable. Restart Flick to try again.".into(),
        ));
        assert!(!searching);
        // The command center, which searched for this text, shows the
        // failure with Try Again instead of "Searching online…".
        assert!(matches!(
            online_state(true, searching, None, error.as_deref()),
            Online::Failed(reason) if reason.contains("unavailable")
        ));
        // So does the menu under the search field.
        assert!(matches!(
            search_menu_online("big buck", searching, None, error.as_deref()),
            Some(Online::Failed(_))
        ));
        // A request that got there is searching until its answer.
        let (searching, error) = submitted(Ok(()));
        assert!(searching && error.is_none());
        assert!(matches!(
            online_state(true, searching, None, None),
            Online::Searching([])
        ));
    }

    #[test]
    fn search_menu_arrows_enter_move_and_leave_through_the_field() {
        // Down from the field enters the first row; Up stays in the field.
        assert_eq!(search_menu_step(None, 1, 3), Some(0));
        assert_eq!(search_menu_step(None, -1, 3), None);
        // Rows move by one and stop at the last.
        assert_eq!(search_menu_step(Some(0), 1, 3), Some(1));
        assert_eq!(search_menu_step(Some(2), 1, 3), Some(2));
        // Up from the first row returns to the field.
        assert_eq!(search_menu_step(Some(1), -1, 3), Some(0));
        assert_eq!(search_menu_step(Some(0), -1, 3), None);
        // A menu with only notes has no rows to enter.
        assert_eq!(search_menu_step(None, 1, 0), None);
    }
    use crate::store::{Settings, Sort};
    use gpui::{Resource, UniformListScrollHandle, point, px};
    use std::{path::PathBuf, rc::Rc};

    #[test]
    fn keyboard_paging_reaches_last_result_and_chooser_actions_without_overscroll() {
        let viewport = px(240.);
        // 150 remote rows followed by destination and confirmation actions.
        let content = px(150. * 64. + 140.);
        let max = content - viewport;
        let mut offset = px(0.);
        for _ in 0..100 {
            offset = scroll_key_offset("pagedown", offset, max, viewport).unwrap();
            assert!(offset >= -max && offset <= px(0.));
        }
        assert_eq!(offset, -max);
        assert_eq!(-offset + viewport, content);
        assert_eq!(
            scroll_key_offset("home", offset, max, viewport),
            Some(px(0.))
        );
        assert_eq!(scroll_key_offset("end", px(0.), max, viewport), Some(-max));
        for _ in 0..100 {
            offset = scroll_key_offset("pageup", offset, max, viewport).unwrap();
        }
        assert_eq!(offset, px(0.));
        for key in ["pageup", "pagedown", "home", "end"] {
            assert_eq!(
                scroll_key_offset(key, px(0.), px(0.), viewport),
                Some(px(0.))
            );
        }
        // Tab and arrows must continue to their existing focus/navigation handlers.
        assert_eq!(scroll_key_offset("tab", offset, max, viewport), None);
        assert_eq!(scroll_key_offset("down", offset, max, viewport), None);
    }

    #[test]
    fn arrow_keys_move_through_a_card_grid() {
        // 7 cards in 3 columns: rows [0 1 2] [3 4 5] [6].
        assert_eq!(GridStep::Right.target(1, 3, 7), Some(2));
        assert_eq!(GridStep::Right.target(6, 3, 7), None);
        assert_eq!(GridStep::Left.target(3, 3, 7), Some(2));
        assert_eq!(GridStep::Left.target(0, 3, 7), None);
        assert_eq!(GridStep::Up.target(4, 3, 7), Some(1));
        assert_eq!(GridStep::Up.target(2, 3, 7), None);
        assert_eq!(GridStep::Down.target(1, 3, 7), Some(4));
        assert_eq!(GridStep::Down.target(5, 3, 7), Some(6));
        assert_eq!(GridStep::Down.target(6, 3, 7), None);
        assert_eq!(GridStep::Down.target(0, 0, 1), None);
    }

    #[test]
    fn virtual_grid_rows_cover_large_libraries_without_overrun() {
        for count in [0usize, 1, 100, 1_000, 5_000, 10_000] {
            for columns in [1, 3, 7] {
                let rows = count.div_ceil(columns);
                let items = (0..rows)
                    .flat_map(|row| grid_row_range(row, columns, count))
                    .collect::<Vec<_>>();
                assert_eq!(items, (0..count).collect::<Vec<_>>());
                assert_eq!(grid_row_range(rows + 1, columns, count), count..count);
            }
        }
        assert_eq!(grid_row_range(1, 3, 5), 3..5);
    }

    #[test]
    fn query_cache_reuses_results_and_invalidates_on_query_filter_sort_and_revision() {
        let mut data = Settings::default();
        let alpha = PathBuf::from("/fixture/Alpha.mkv");
        let beta = PathBuf::from("/fixture/Beta.mkv");
        data.restore_videos([alpha.clone(), beta.clone()]);
        let state = LibraryUiState::default();
        let added = state.video_paths(&data, "", VideoFilter::All);
        assert_eq!(&*added, &[beta.clone(), alpha.clone()]);
        assert!(Rc::ptr_eq(
            &added,
            &state.video_paths(&data, "", VideoFilter::All)
        ));
        let query = state.video_paths(&data, "ALPHA", VideoFilter::All);
        assert_eq!(&*query, std::slice::from_ref(&alpha));
        assert!(Rc::ptr_eq(
            &query,
            &state.video_paths(&data, "alpha", VideoFilter::All)
        ));
        data.library_view.sort = Sort::Title;
        assert_eq!(
            &*state.video_paths(&data, "", VideoFilter::All),
            &[alpha.clone(), beta.clone()]
        );
        data.remember(&alpha, 30., 100.);
        assert_eq!(
            &*state.video_paths(&data, "", VideoFilter::InProgress),
            std::slice::from_ref(&alpha)
        );
        data.mark_watched(&beta);
        assert_eq!(
            &*state.video_paths(&data, "", VideoFilter::Unwatched),
            std::slice::from_ref(&alpha)
        );
        let before = state.video_paths(&data, "", VideoFilter::All);
        data.remove_video(&alpha);
        let after = state.video_paths(&data, "", VideoFilter::All);
        assert!(!Rc::ptr_eq(&before, &after));
        assert_eq!(&*after, &[beta]);
    }

    #[test]
    fn poster_lru_evicts_cold_entries_and_never_exceeds_capacity() {
        let mut lru = PosterLru::default();
        let resource = |index| Resource::from(PathBuf::from(format!("/posters/{index}.png")));
        for index in 0..POSTER_CACHE_CAPACITY {
            assert_eq!(lru.touch(&resource(index)), None);
        }
        assert_eq!(lru.touch(&resource(0)), None);
        assert_eq!(
            lru.touch(&resource(POSTER_CACHE_CAPACITY)),
            Some(resource(1))
        );
        for index in POSTER_CACHE_CAPACITY + 1..5_000 {
            assert!(lru.touch(&resource(index)).is_some());
            assert_eq!(lru.0.len(), POSTER_CACHE_CAPACITY);
        }
    }

    #[test]
    fn large_viewports_pin_every_visible_poster_and_evict_old_viewports() {
        let mut lru = PosterLru::default();
        let resource = |index| Resource::from(PathBuf::from(format!("/posters/{index}.png")));
        let visible = (0..180)
            .map(resource)
            .collect::<std::collections::HashSet<_>>();
        for index in 0..180 {
            assert_eq!(lru.touch_protected(&resource(index), &visible), None);
        }
        for _ in 0..3 {
            for index in 0..180 {
                assert_eq!(lru.touch_protected(&resource(index), &visible), None);
            }
            assert_eq!(lru.0.len(), 180);
        }
        let next = (180..360)
            .map(resource)
            .collect::<std::collections::HashSet<_>>();
        for index in 180..360 {
            assert!(lru.touch_protected(&resource(index), &next).is_some());
        }
        assert_eq!(lru.0.len(), 180);
        assert!(lru.0.iter().all(|entry| next.contains(entry)));
    }

    #[test]
    fn tab_moves_through_actions_and_across_unrendered_row_boundaries() {
        use FocusSlot::*;
        assert_eq!(
            tab_target(99, 10_000, Primary, false, true),
            Some((99, Remove))
        );
        assert_eq!(
            tab_target(99, 10_000, Remove, false, true),
            Some((99, Delete))
        );
        assert_eq!(
            tab_target(99, 10_000, Delete, false, true),
            Some((100, Primary))
        );
        assert_eq!(
            tab_target(100, 10_000, Primary, true, true),
            Some((99, Delete))
        );
        assert_eq!(
            tab_target(100, 10_000, Delete, true, true),
            Some((100, Remove))
        );
        assert_eq!(
            tab_target(100, 10_000, Remove, true, true),
            Some((100, Primary))
        );
        assert_eq!(tab_target(0, 10_000, Primary, true, true), None);
        assert_eq!(tab_target(9_999, 10_000, Delete, false, true), None);
        assert_eq!(
            tab_target(99, 10_000, Primary, false, false),
            Some((100, Primary))
        );
    }

    #[test]
    fn tab_moves_through_a_more_button_as_one_action() {
        use FocusSlot::*;
        let tab = |index, slot, reverse| card_tab_target(index, 10, slot, reverse, true, true);
        assert_eq!(tab(3, Primary, false), Some((3, Remove)));
        assert_eq!(tab(3, Remove, false), Some((4, Primary)));
        assert_eq!(tab(4, Primary, true), Some((3, Remove)));
        assert_eq!(tab(3, Remove, true), Some((3, Primary)));
        assert_eq!(tab(9, Remove, false), None);
        // Two buttons keep both stops.
        assert_eq!(
            card_tab_target(3, 10, Remove, false, true, false),
            Some((3, Delete))
        );
    }

    /// macOS keeps a card's actions behind one More button that appears on
    /// hover or keyboard focus. Appearing changes only its opacity, and the
    /// poster's button sits over the poster, outside the card's layout, so
    /// nothing moves and the card keeps its height. The other styles keep
    /// their buttons.
    #[test]
    fn mac_card_actions_appear_without_moving_anything() {
        use CardActions::*;
        let fonts = crate::theme::Fonts::for_tests();
        for (style, expected) in [
            (Style::Mac, MoreOnHover),
            (Style::Vercel, MoreBesideTitle),
            (Style::Cloudflare, MoreBesideTitle),
            (Style::Windows, Buttons),
            (Style::Gnome, Buttons),
            (Style::Linear, Buttons),
            (Style::PostHog, Buttons),
        ] {
            let t = Theme::new(style, true, None, &fonts);
            assert_eq!(card_actions(&t), expected, "{style:?}");
            // One More button is one Tab stop, in the Remove slot.
            assert_eq!(more_menu(&t), expected != Buttons, "{style:?}");
        }
        let mut hidden = reveal_on_hover(div().w(px(26.)).h(px(26.)), "card".into(), false);
        let mut shown = reveal_on_hover(div().w(px(26.)).h(px(26.)), "card".into(), true);
        assert_eq!(hidden.style().opacity, Some(0.));
        let mut at_rest = hidden.style().clone();
        at_rest.opacity = None;
        assert_eq!(&at_rest, shown.style(), "only the opacity differs");
        assert_eq!(
            poster_more_glass().style().position,
            Some(gpui::Position::Absolute)
        );
        // Keyboard focus and an open menu show it without the pointer.
        assert!(more_revealed(true, false));
        assert!(more_revealed(false, true));
        assert!(!more_revealed(false, false));
    }

    #[test]
    fn virtual_measurement_follows_scroll_and_clamps_after_filtering() {
        let scroll = UniformListScrollHandle::new();
        scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-8_000.)));
        assert_eq!(first_visible_row(&scroll, px(80.), 10_000), 100);
        assert_eq!(first_visible_row(&scroll, px(80.), 5), 4);
        assert_eq!(first_visible_row(&scroll, px(80.), 0), 0);
    }

    #[test]
    fn stable_focus_ids_follow_paths_and_scope_actions_to_the_section() {
        let path = PathBuf::from("/fixture/show.mkv");
        assert_eq!(video_id("library", &path), video_id("library", &path));
        assert_ne!(video_id("library", &path), video_id("history", &path));
        assert_ne!(
            action_id("library", &path, FocusSlot::Delete),
            action_id("history", &path, FocusSlot::Delete)
        );
        assert_ne!(
            action_id("library", &path, FocusSlot::Delete),
            action_id("library", &path, FocusSlot::Remove)
        );
    }

    #[test]
    fn batched_import_keeps_valid_file_and_error_order() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("First.mkv");
        let second = dir.path().join("Second.mp4");
        let invalid = dir.path().join("Notes.txt");
        let missing = dir.path().join("Missing.mkv");
        for path in [&first, &second, &invalid] {
            std::fs::write(path, b"local import fixture").unwrap();
        }
        let (videos, errors) =
            validate_library_files(vec![second.clone(), invalid, first.clone(), missing]);
        assert_eq!(
            videos,
            vec![
                second.canonicalize().unwrap(),
                first.canonicalize().unwrap()
            ]
        );
        assert_eq!(errors.len(), 2);
        assert!(errors[0].contains("Notes.txt"));
        assert!(errors[1].contains("Missing.mkv"));
    }

    #[test]
    fn ten_thousand_video_queries_reuse_the_result_set_until_data_changes() {
        let mut data = Settings::default();
        data.restore_videos(
            (0..10_000).map(|index| PathBuf::from(format!("/fixture/clip{index:05}.mkv"))),
        );
        let state = LibraryUiState::default();
        let paths = state.video_paths(&data, "clip", VideoFilter::All);
        assert_eq!(paths.len(), 10_000);
        for _ in 0..100 {
            assert!(Rc::ptr_eq(
                &paths,
                &state.video_paths(&data, "clip", VideoFilter::All)
            ));
        }
        assert_eq!(
            &*state.video_paths(&data, "CLIP09999", VideoFilter::All),
            &[PathBuf::from("/fixture/clip09999.mkv")]
        );
        data.library[9_999].title = "Renamed".to_owned();
        data.invalidate();
        assert!(
            state
                .video_paths(&data, "clip09999", VideoFilter::All)
                .is_empty()
        );
        assert_eq!(
            &*state.video_paths(&data, "renamed", VideoFilter::All),
            &[PathBuf::from("/fixture/clip09999.mkv")]
        );
    }

    #[test]
    fn scroll_positions_survive_query_invalidation_and_remain_separate_per_page_and_show() {
        let state = LibraryUiState::default();
        let history = state.scroll("history");
        history
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-880.)));
        let show = state.scroll("episodes:a");
        show.0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(-176.)));
        state.invalidate();
        assert!(Rc::ptr_eq(&history.0, &state.scroll("history").0));
        assert_eq!(
            state.scroll("history").0.borrow().base_handle.offset().y,
            px(-880.)
        );
        assert_eq!(
            state.scroll("episodes:a").0.borrow().base_handle.offset().y,
            px(-176.)
        );
        assert_eq!(
            state.scroll("episodes:b").0.borrow().base_handle.offset().y,
            px(0.)
        );
        assert_eq!(
            state.scroll("library").0.borrow().base_handle.offset().y,
            px(0.)
        );
    }

    #[test]
    fn show_watched_counts_refresh_after_history_changes() {
        let mut data = Settings::default();
        let first = PathBuf::from("/fixture/Example.S01E01.mkv");
        let second = PathBuf::from("/fixture/Example.S01E02.mkv");
        data.restore_videos([first.clone(), second]);
        let show = data.shows()[0].clone();
        let state = LibraryUiState::default();
        assert_eq!(state.show_unwatched(&data, &show), 2);
        data.mark_watched(&first);
        assert_eq!(state.show_unwatched(&data, &show), 1);
        data.mark_unwatched(&first);
        assert_eq!(state.show_unwatched(&data, &show), 2);
    }
}
