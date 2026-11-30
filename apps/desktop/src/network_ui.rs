//! The Network page of the desktop library.

use super::{
    chrome_ui::{notice, spinner},
    *,
};
use crate::i18n::{tr, trf};
use crate::{
    network::{self, Server, Worker},
    store::{PodcastSubscription, RadioStation},
};
use flick_network::{
    podcast::{Episode, SearchResult},
    shares::{Protocol, Share},
    upnp::Entry,
};
use gpui::{AnyElement, FontWeight, ScrollStrategy, UniformListScrollHandle, point, uniform_list};
use reqwest::Url;
use tokio::sync::oneshot::{Receiver, error::TryRecvError};

const LOADING_DELAY: Duration = Duration::from_millis(180);
const LOADING_MINIMUM: Duration = Duration::from_millis(300);

#[derive(Default)]
enum Load<T> {
    #[default]
    Idle,
    Pending {
        reply: Receiver<anyhow::Result<T>>,
        since: Instant,
        shown: Option<Instant>,
        ready: Option<T>,
    },
    Ready(T),
    Failed,
    Canceled,
}

impl<T> Load<T> {
    fn start(reply: Option<Receiver<anyhow::Result<T>>>) -> Self {
        match reply {
            Some(reply) => Self::Pending {
                reply,
                since: Instant::now(),
                shown: None,
                ready: None,
            },
            None => Self::Failed,
        }
    }

    fn pending(&self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    fn get(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    fn poll(&mut self, now: Instant, visible: bool) -> bool {
        let Self::Pending {
            reply,
            since,
            shown,
            ready,
        } = self
        else {
            return false;
        };
        if ready.is_none() {
            match reply.try_recv() {
                Ok(Ok(value)) => *ready = Some(value),
                Ok(Err(error)) => {
                    tracing::warn!(error = ?error, "Network request failed");
                    *self = Self::Failed;
                    return true;
                }
                Err(TryRecvError::Closed) => {
                    *self = Self::Failed;
                    return true;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if ready.is_some()
            && (!visible || shown.is_none_or(|at| now.duration_since(at) >= LOADING_MINIMUM))
        {
            *self = Self::Ready(ready.take().unwrap());
            return true;
        }
        if visible && shown.is_none() && now.duration_since(*since) >= LOADING_DELAY {
            *shown = Some(now);
            return true;
        }
        false
    }
}

type Rows<T> = Load<Vec<T>>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Media,
    Shares,
    Radio,
    Podcasts,
}

fn sections() -> [(Section, &'static str); 4] {
    [
        (Section::Media, tr("Media Servers")),
        (Section::Shares, tr("Shared Folders")),
        (Section::Radio, tr("Internet Radio")),
        (Section::Podcasts, tr("Podcasts")),
    ]
}

struct Folder {
    id: String,
    name: String,
}

struct MediaBrowser {
    server: Server,
    path: Vec<Folder>,
    entries: Load<Arc<[Entry]>>,
}

struct Episodes {
    podcast: PodcastSubscription,
    entries: Load<Arc<[Episode]>>,
}

#[derive(Default)]
struct Artwork {
    entries: HashMap<Url, Load<Arc<RenderImage>>>,
    used: VecDeque<Url>,
}

impl Artwork {
    fn image(&mut self, url: Url, worker: &Worker) -> Option<Arc<RenderImage>> {
        if let Some(index) = self.used.iter().position(|key| *key == url) {
            self.used.remove(index);
        }
        self.used.push_back(url.clone());
        self.entries
            .entry(url.clone())
            .or_insert_with(|| Load::start(Some(worker.artwork(url))))
            .get()
            .cloned()
    }

    fn poll(&mut self, now: Instant, window: &mut Window) -> bool {
        while self.used.len() > 96 {
            if let Some(key) = self.used.pop_front()
                && let Some(Load::Ready(image)) = self.entries.remove(&key)
            {
                let _ = window.drop_image(image);
            }
        }
        let mut changed = false;
        for image in self.entries.values_mut() {
            changed |= image.poll(now, false);
        }
        changed
    }
}

pub(super) struct NetworkUi {
    worker: Option<Worker>,
    section: Section,
    servers: Load<Arc<[Server]>>,
    shares: Load<Arc<[Share]>>,
    connecting: HashMap<Url, Load<()>>,
    browser: Option<MediaBrowser>,
    radio_input: Entity<TextInput>,
    station_query: String,
    stations: Rows<RadioStation>,
    radio_rows: Arc<[RadioStation]>,
    favorite_ids: HashSet<String>,
    podcast_input: Entity<TextInput>,
    podcast_query: String,
    podcasts: Load<Arc<[SearchResult]>>,
    subscriptions: Arc<[PodcastSubscription]>,
    subscription_urls: HashSet<String>,
    episodes: Option<Episodes>,
    scroll: UniformListScrollHandle,
    artwork: RefCell<Artwork>,
}

impl NetworkUi {
    pub(super) fn new(cx: &mut Context<Flick>) -> Self {
        let radio_input = cx.new(|cx| TextInput::with_placeholder(cx, tr("Search stations")));
        let podcast_input = cx.new(|cx| TextInput::with_placeholder(cx, tr("Search podcasts")));
        cx.subscribe(&radio_input, |this, _, event, cx| {
            if matches!(event, InputEvent::Submit) {
                this.submit_network_search(Section::Radio, cx);
            }
        })
        .detach();
        cx.subscribe(&podcast_input, |this, _, event, cx| {
            if matches!(event, InputEvent::Submit) {
                this.submit_network_search(Section::Podcasts, cx);
            }
        })
        .detach();
        Self {
            worker: None,
            section: Section::Media,
            servers: Load::Idle,
            shares: Load::Idle,
            connecting: HashMap::new(),
            browser: None,
            radio_input,
            station_query: String::new(),
            stations: Load::Idle,
            radio_rows: Arc::new([]),
            favorite_ids: HashSet::new(),
            podcast_input,
            podcast_query: String::new(),
            podcasts: Load::Idle,
            subscriptions: Arc::new([]),
            subscription_urls: HashSet::new(),
            episodes: None,
            scroll: UniformListScrollHandle::new(),
            artwork: RefCell::default(),
        }
    }

    fn worker(&mut self) -> Option<&Worker> {
        if self.worker.is_none() {
            match Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => tracing::warn!(%error, "Could not start the network worker"),
            }
        }
        self.worker.as_ref()
    }

    fn request<T: Send + 'static>(
        &mut self,
        task: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    ) -> Load<T> {
        Load::start(self.worker().map(|worker| worker.request(task)))
    }

    pub(super) fn inputs(&self) -> [&Entity<TextInput>; 2] {
        [&self.radio_input, &self.podcast_input]
    }
}

impl Flick {
    pub(super) fn open_network_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_radio_rows();
        self.refresh_subscriptions();
        self.search_network_lan(Section::Media, cx);
        self.search_network_lan(Section::Shares, cx);
        if self.network_ui.section == Section::Radio
            && matches!(self.network_ui.stations, Load::Idle)
        {
            self.search_radio(cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LOADING_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| this.poll_network(window, cx));
        })
        .detach();
    }

    pub(super) fn poll_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let active = self.view == View::Library && self.page == Page::Network;
        let ui = &mut self.network_ui;
        let media = active && ui.section == Section::Media;
        let shares = active && ui.section == Section::Shares;
        let radio = active && ui.section == Section::Radio;
        let podcasts = active && ui.section == Section::Podcasts;
        let mut changed = ui.servers.poll(now, media && ui.browser.is_none());
        changed |= ui.shares.poll(now, shares);
        for connection in ui.connecting.values_mut() {
            changed |= connection.poll(now, shares);
        }
        if let Some(browser) = &mut ui.browser {
            changed |= browser.entries.poll(now, media);
        }
        changed |= ui.podcasts.poll(now, podcasts && ui.episodes.is_none());
        if let Some(episodes) = &mut ui.episodes {
            changed |= episodes.entries.poll(now, podcasts);
        }
        changed |= ui.artwork.borrow_mut().poll(now, window);
        if ui.stations.poll(now, radio) {
            self.refresh_radio_rows();
            changed = true;
        }
        if active && changed {
            cx.notify();
        }
    }

    fn select_network_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.network_ui.section == section {
            return;
        }
        self.network_ui.section = section;
        self.reset_network_scroll();
        if section == Section::Radio && matches!(self.network_ui.stations, Load::Idle) {
            self.search_radio(cx);
        }
        cx.notify();
    }

    fn reset_network_scroll(&self) {
        let mut scroll = self.network_ui.scroll.0.borrow_mut();
        scroll.deferred_scroll_to_item = None;
        scroll.base_handle.set_offset(point(px(0.), px(0.)));
    }

    fn search_network_lan(&mut self, section: Section, cx: &mut Context<Self>) {
        let ui = &mut self.network_ui;
        match section {
            Section::Media => {
                ui.servers = ui.request(async { Ok(network::media_servers().await?.into()) });
            }
            Section::Shares => {
                ui.shares = ui.request(async { Ok(network::shared_folders().await?.into()) });
            }
            _ => return,
        }
        cx.notify();
    }

    fn browse_media(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.network_ui;
        let Some(browser) = &ui.browser else { return };
        let server = browser.server.clone();
        let id = browser
            .path
            .last()
            .map_or("0", |folder| &folder.id)
            .to_owned();
        let entries = ui.request(async { Ok(network::browse(server, id).await?.into()) });
        if let Some(browser) = &mut ui.browser {
            browser.entries = entries;
        }
        self.reset_network_scroll();
        cx.notify();
    }

    fn network_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let section = self.network_ui.section;
        let ui = &mut self.network_ui;
        match section {
            Section::Media => {
                if let Some(browser) = &mut ui.browser
                    && browser.path.pop().is_some()
                {
                    self.browse_media(cx);
                    return;
                }
                ui.browser = None;
            }
            Section::Podcasts => ui.episodes = None,
            _ => return,
        }
        self.focus_network_anchor(window, cx);
        self.reset_network_scroll();
        cx.notify();
    }

    fn focus_network_anchor(&self, window: &mut Window, cx: &App) {
        if self.chosen_by == player_ui::Origin::Keyboard {
            let index = sections()
                .iter()
                .position(|(section, _)| *section == self.network_ui.section)
                .unwrap_or_default();
            let id = match index {
                0 | 1 => ("network-section", index),
                _ => ("network-section-online", index - 2),
            };
            self.control_handle(&id.into(), cx).focus(window);
        }
    }

    fn connect_network_share(&mut self, share: Share, cx: &mut Context<Self>) {
        let ui = &mut self.network_ui;
        let url = share.url.clone();
        if !ui.connecting.get(&url).is_some_and(Load::pending) {
            let load = ui.request(network::connect_share(share));
            ui.connecting.insert(url, load);
            cx.notify();
        }
    }

    fn submit_network_search(&mut self, section: Section, cx: &mut Context<Self>) {
        match section {
            Section::Radio => {
                self.network_ui.station_query = self
                    .network_ui
                    .radio_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_owned();
                self.search_radio(cx);
            }
            Section::Podcasts => {
                self.network_ui.podcast_query = self
                    .network_ui
                    .podcast_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_owned();
                self.search_podcasts(cx);
            }
            _ => {}
        }
    }

    fn search_radio(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.network_ui;
        let query = ui.station_query.clone();
        ui.stations = Load::start(
            ui.worker()
                .map(|worker| worker.request(Worker::stations(worker.radio(), query))),
        );
        self.refresh_radio_rows();
        self.reset_network_scroll();
        cx.notify();
    }

    fn refresh_radio_rows(&mut self) {
        let ui = &mut self.network_ui;
        let favorites = &self.store.data.network.favorite_stations;
        ui.favorite_ids = favorites.iter().map(|station| station.id.clone()).collect();
        ui.radio_rows =
            network::radio_rows(favorites, ui.stations.get().map_or(&[], Vec::as_slice)).into();
    }

    fn toggle_radio_favorite(&mut self, station: RadioStation, cx: &mut Context<Self>) {
        let favorites = &mut self.store.data.network.favorite_stations;
        if self.network_ui.favorite_ids.contains(&station.id) {
            favorites.retain(|favorite| favorite.id != station.id);
        } else {
            favorites.push(station);
        }
        self.refresh_radio_rows();
        self.persist();
        cx.notify();
    }

    fn search_podcasts(&mut self, cx: &mut Context<Self>) {
        let ui = &mut self.network_ui;
        let query = ui.podcast_query.clone();
        ui.podcasts = if query.is_empty() {
            Load::Idle
        } else {
            ui.request(async { Ok(network::search_podcasts(query).await?.into()) })
        };
        self.reset_network_scroll();
        cx.notify();
    }

    fn refresh_subscriptions(&mut self) {
        let podcasts = &self.store.data.network.podcasts;
        self.network_ui.subscription_urls = podcasts
            .iter()
            .map(|podcast| podcast.feed_url.clone())
            .collect();
        self.network_ui.subscriptions = podcasts.clone().into();
    }

    fn toggle_subscription(&mut self, podcast: PodcastSubscription, cx: &mut Context<Self>) {
        let subscriptions = &mut self.store.data.network.podcasts;
        if self
            .network_ui
            .subscription_urls
            .contains(&podcast.feed_url)
        {
            subscriptions.retain(|saved| saved.feed_url != podcast.feed_url);
        } else {
            subscriptions.push(podcast);
        }
        self.refresh_subscriptions();
        self.persist();
        cx.notify();
    }

    fn open_podcast(&mut self, podcast: PodcastSubscription, cx: &mut Context<Self>) {
        let requested = podcast.clone();
        let entries = self
            .network_ui
            .request(async { Ok(network::podcast_episodes(requested).await?.into()) });
        self.network_ui.episodes = Some(Episodes { podcast, entries });
        self.reset_network_scroll();
        cx.notify();
    }

    pub(super) fn network_page(&self, cx: &Context<Self>) -> Div {
        let ui = &self.network_ui;
        let tabs = h_flex()
            .flex_wrap()
            .gap_2()
            .child(self.network_tabs("network-section", &sections()[..2], cx))
            .child(self.network_tabs("network-section-online", &sections()[2..], cx));
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .gap_3()
            .child(h_flex().flex_none().child(tabs))
            .child(match ui.section {
                Section::Media => self.media_network(cx),
                Section::Shares => self.shares_network(cx),
                Section::Radio => self.radio_network(cx),
                Section::Podcasts => self.podcast_network(cx),
            })
    }

    fn network_tabs(
        &self,
        id: &'static str,
        options: &[(Section, &'static str)],
        cx: &Context<Self>,
    ) -> Div {
        self.segmented(
            id,
            options,
            self.network_ui.section,
            cx,
            |this, section, _, cx| {
                this.select_network_section(section, cx);
            },
        )
    }

    fn media_network(&self, cx: &Context<Self>) -> Div {
        let ui = &self.network_ui;
        let mut pane = network_pane();
        if let Some(browser) = &ui.browser {
            let root = display_name(&browser.server.name, tr("Media server"));
            let (title, ancestors) = match browser.path.split_last() {
                Some((current, parents)) => {
                    let ancestors = std::iter::once(root)
                        .chain(parents.iter().map(|folder| folder.name.as_str()))
                        .map(|name| shorten(name, 36))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    (current.name.as_str(), Some(ancestors))
                }
                None => (root, None),
            };
            pane = pane.child(self.network_back_line(title, ancestors, cx));
            return pane
                .children(self.load_state(
                    &browser.entries,
                    (
                        "media-folder",
                        tr("Opening folder…"),
                        tr("This folder has no videos, music, or subfolders."),
                        tr("Could not open this folder."),
                    ),
                    |this, cx| this.browse_media(cx),
                    |this, _| this.network_ui.browser.as_mut().unwrap().entries = Load::Canceled,
                    cx,
                ))
                .children(browser.entries.get().map(|rows| {
                    self.network_list("media-entries", rows.clone(), Self::media_entry_row, cx)
                }));
        }
        pane.child(self.discovery_action(Section::Media, &ui.servers, cx))
            .children(self.load_state(
                &ui.servers,
                (
                "media-discovery",
                tr("Searching for media servers…"),
                tr("No media servers answered. Check that a UPnP or DLNA server is running on this network."),
                tr("Could not search for media servers. Check your local network connection."),
                ),
                |this, cx| this.search_network_lan(Section::Media, cx),
                |this, _| this.network_ui.servers = Load::Canceled,
                cx,
            ))
            .children(ui.servers.get().map(|rows| {
                self.network_list("media-servers", rows.clone(), Self::media_server_row, cx)
            }))
    }

    fn shares_network(&self, cx: &Context<Self>) -> Div {
        let load = &self.network_ui.shares;
        network_pane()
            .child(self.discovery_action(Section::Shares, load, cx))
            .children(self.load_state(
                load,
                (
                "share-discovery",
                tr("Searching for shared folders…"),
                tr("No shared folders were advertised. Turn on file sharing on a device on this network."),
                tr("Could not search for shared folders. Check your local network connection."),
                ),
                |this, cx| this.search_network_lan(Section::Shares, cx),
                |this, _| this.network_ui.shares = Load::Canceled,
                cx,
            ))
            .children(load.get().filter(|rows| !rows.is_empty()).map(|rows| {
                network_pane()
                    .child(network_text(cx.theme(), tr("Once the share is mounted, add it to your library like any other folder.")))
                    .child(self.network_list("network-shares", rows.clone(), Self::share_row, cx))
            }))
    }

    fn radio_network(&self, cx: &Context<Self>) -> Div {
        let ui = &self.network_ui;
        let top = ui.station_query.is_empty();
        let empty = if top {
            tr("No stations were returned.").to_owned()
        } else {
            trf(
                "No stations match “{0}”. Clear the search to see top stations.",
                &[&shorten(&ui.station_query, 48)],
            )
        };
        network_pane()
            .child(self.network_search(Section::Radio, top, cx))
            .children(self.load_state(
                &ui.stations,
                (
                    "radio-directory",
                    if top {
                        tr("Loading top stations…")
                    } else {
                        tr("Searching for stations…")
                    },
                    &empty,
                    tr("Could not reach Radio Browser. Check your internet connection."),
                ),
                |this, cx| this.search_radio(cx),
                |this, _| this.network_ui.stations = Load::Canceled,
                cx,
            ))
            .when(
                top && ui.stations.get().is_some_and(|rows| !rows.is_empty()),
                |d| {
                    d.child(network_text(
                        cx.theme(),
                        if ui.favorite_ids.is_empty() {
                            tr("Top stations")
                        } else {
                            tr("Favorites, then top stations")
                        },
                    ))
                },
            )
            .child(self.network_list("radio-stations", ui.radio_rows.clone(), Self::radio_row, cx))
    }

    fn podcast_network(&self, cx: &Context<Self>) -> Div {
        let ui = &self.network_ui;
        let mut pane = network_pane();
        if let Some(episodes) = &ui.episodes {
            let title = display_name(&episodes.podcast.name, tr("Podcast"));
            let podcast = episodes.podcast.clone();
            pane = pane.child(self.network_back_line(title, None, cx));
            return pane
                .children(self.load_state(
                    &episodes.entries,
                    (
                        "podcast-episodes",
                        tr("Loading episodes…"),
                        tr("This feed has no episodes."),
                        tr("Could not load the podcast feed. Check your internet connection."),
                    ),
                    move |this, cx| this.open_podcast(podcast.clone(), cx),
                    |this, _| this.network_ui.episodes.as_mut().unwrap().entries = Load::Canceled,
                    cx,
                ))
                .children(episodes.entries.get().map(|rows| {
                    self.network_list("episode-list", rows.clone(), Self::episode_row, cx)
                }));
        }
        pane = pane.child(self.network_search(Section::Podcasts, ui.podcast_query.is_empty(), cx));
        if ui.podcast_query.is_empty() {
            return if ui.subscriptions.is_empty() {
                pane.child(network_text(
                    cx.theme(),
                    tr("Search for a podcast to subscribe."),
                ))
            } else {
                pane.child(network_text(cx.theme(), tr("Subscriptions")))
                    .child(self.network_list(
                        "subscription-list",
                        ui.subscriptions.clone(),
                        Self::subscription_row,
                        cx,
                    ))
            };
        }
        pane.children(self.load_state(
            &ui.podcasts,
            (
                "podcast-search",
                tr("Searching for podcasts…"),
                &trf(
                    "No podcasts match “{0}”. Clear the search to see subscriptions.",
                    &[&shorten(&ui.podcast_query, 48)],
                ),
                tr("Could not reach the podcast directory. Check your internet connection."),
            ),
            |this, cx| this.search_podcasts(cx),
            |this, _| this.network_ui.podcasts = Load::Canceled,
            cx,
        ))
        .children(
            ui.podcasts.get().map(|rows| {
                self.network_list("podcast-results", rows.clone(), Self::podcast_row, cx)
            }),
        )
    }

    fn discovery_action<T>(&self, section: Section, load: &Load<T>, cx: &Context<Self>) -> Div {
        let id = if section == Section::Media {
            "media-discovery"
        } else {
            "share-discovery"
        };
        let label = if matches!(load, Load::Idle) {
            tr("Search")
        } else {
            tr("Search Again")
        };
        h_flex()
            .flex_none()
            .children(matches!(load, Load::Ready(_) | Load::Idle).then(|| {
                self.button(
                    (id, 1_usize),
                    Some("search"),
                    label,
                    false,
                    cx,
                    move |this, _, cx| {
                        this.search_network_lan(section, cx);
                    },
                )
            }))
    }

    fn network_back_line(&self, title: &str, ancestors: Option<String>, cx: &Context<Self>) -> Div {
        h_flex()
            .gap_3()
            .flex_none()
            .child(self.button(
                "network-back",
                Some("arrow-left"),
                tr("Back"),
                false,
                cx,
                |this, window, cx| this.network_back(window, cx),
            ))
            .child(
                v_flex()
                    .min_w(px(0.))
                    .flex_1()
                    .children(ancestors.map(|path| network_text(cx.theme(), path).truncate()))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.to_owned()),
                    ),
            )
    }

    fn network_search(&self, section: Section, root: bool, cx: &Context<Self>) -> Div {
        let (input, submit, clear) = if section == Section::Radio {
            (
                &self.network_ui.radio_input,
                "submit-radio-search",
                "clear-radio-search",
            )
        } else {
            (
                &self.network_ui.podcast_input,
                "submit-podcast-search",
                "clear-podcast-search",
            )
        };
        h_flex()
            .flex_none()
            .gap_2()
            .child(self.text_field(input, cx).flex_1())
            .child(
                self.button(submit, None, tr("Search"), false, cx, move |this, _, cx| {
                    this.submit_network_search(section, cx);
                }),
            )
            .when(!root, |d| {
                d.child(self.button(
                    clear,
                    None,
                    tr("Clear"),
                    false,
                    cx,
                    move |this, window, cx| {
                        let input = if section == Section::Radio {
                            &this.network_ui.radio_input
                        } else {
                            &this.network_ui.podcast_input
                        };
                        input.focus_handle(cx).focus(window);
                        input.update(cx, |input, cx| input.set_value("", cx));
                        this.submit_network_search(section, cx);
                    },
                ))
            })
    }

    fn load_state<T>(
        &self,
        load: &Load<impl AsRef<[T]>>,
        (id, loading, empty, failure): (&'static str, &'static str, &str, &str),
        retry: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cancel: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let t = cx.theme();
        match load {
            Load::Ready(rows) if !rows.as_ref().is_empty() => None,
            Load::Pending { shown, .. } => Some(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .min_h(t.font(34.))
                    .children(shown.map(|_| spinner(t, (id, 0_usize), 16., t.muted)))
                    .children(shown.map(|_| network_text(t, loading)))
                    .child(self.button(
                        (id, 1_usize),
                        None,
                        tr("Cancel"),
                        false,
                        cx,
                        move |this, _, cx| {
                            cancel(this, cx);
                            cx.notify();
                        },
                    )),
            ),
            Load::Ready(_) => Some(network_text(t, empty.to_owned())),
            Load::Failed | Load::Canceled => Some(
                notice(
                    t,
                    matches!(load, Load::Failed),
                    if matches!(load, Load::Failed) {
                        failure.to_owned()
                    } else {
                        tr("Canceled.").to_owned()
                    },
                )
                .child(self.button(
                    (id, 1_usize),
                    None,
                    tr("Try Again"),
                    false,
                    cx,
                    move |this, _, cx| retry(this, cx),
                )),
            ),
            Load::Idle => None,
        }
    }

    fn network_list<T: 'static>(
        &self,
        section: &'static str,
        rows: Arc<[T]>,
        draw: fn(&Self, &T, RowPosition, &Context<Self>) -> AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        if rows.is_empty() {
            return div().into_any_element();
        }
        let entity = cx.entity().downgrade();
        let scroll = self.network_ui.scroll.clone();
        let row_height = cx.theme().font(60.);
        let measure = super::library_ui::first_visible_row(&scroll, row_height, rows.len());
        uniform_list(section, rows.len(), move |range, _, cx| {
            let Some(entity) = entity.upgrade() else {
                return Vec::new();
            };
            entity.update(cx, |this, cx| {
                range
                    .map(|index| {
                        let position = RowPosition {
                            section,
                            index,
                            count: rows.len(),
                        };
                        let row = div()
                            .id(("network-list-row", index))
                            .px_1()
                            .py_1()
                            .w_full()
                            .h(row_height)
                            .child(draw(this, &rows[index], position, cx))
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    this.move_network_row(event, position, window, cx);
                                },
                            ));
                        div().child(row)
                    })
                    .collect()
            })
        })
        .with_width_from_item(Some(measure))
        .track_scroll(scroll)
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .into_any_element()
    }

    fn move_network_row(
        &self,
        event: &KeyDownEvent,
        position: RowPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let step = match key.key.as_str() {
            "up" if !modifiers.shift => -1,
            "down" if !modifiers.shift => 1,
            // GPUI sees the rendered rows in the Tab order. Cross the
            // viewport edge before it would jump out of the list.
            "tab" => {
                let focused = window.focused(cx);
                let secondary = self
                    .control_focus
                    .borrow()
                    .get(&position.secondary())
                    .cloned();
                if (!modifiers.shift && secondary.is_some() && focused != secondary)
                    || (modifiers.shift && secondary.is_some() && focused == secondary)
                {
                    return;
                }
                if modifiers.shift { -1 } else { 1 }
            }
            _ => return,
        };
        let Some(index) = position
            .index
            .checked_add_signed(step)
            .filter(|index| *index < position.count)
        else {
            return;
        };
        let next = RowPosition { index, ..position };
        let id = if key.key == "tab" && modifiers.shift && has_secondary(position.section) {
            next.secondary()
        } else {
            next.primary()
        };
        self.focus_network_row(next.index, &id, window, cx);
        cx.stop_propagation();
    }

    fn focus_network_row(
        &self,
        index: usize,
        id: &ElementId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.network_ui
            .scroll
            .scroll_to_item(index, ScrollStrategy::Center);
        self.control_handle(id, cx).focus(window);
        cx.notify();
    }

    fn media_server_row(
        &self,
        server: &Server,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        let server = server.clone();
        let name = display_name(&server.name, tr("Media server")).to_owned();
        self.network_row(
            position.primary(),
            DisplayRow::new("monitor", &name, tr("Browse server")),
            cx,
            move |this, window, cx| {
                this.network_ui.browser = Some(MediaBrowser {
                    server: server.clone(),
                    path: Vec::new(),
                    entries: Load::Idle,
                });
                this.focus_network_back(window, cx);
                this.browse_media(cx);
            },
        )
        .into_any_element()
    }

    fn media_entry_row(
        &self,
        entry: &Entry,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = position.primary();
        match entry {
            Entry::Container(folder) => {
                let object = folder.id.clone();
                let title = display_name(&folder.title, tr("Folder"));
                let name = title.to_owned();
                let detail = match folder.child_count {
                    Some(1) => "1 item".to_owned(),
                    Some(count) => trf("{0} items", &[&count]),
                    None => tr("Folder").to_owned(),
                };
                self.network_row(
                    id,
                    DisplayRow::new("folder-open", title, &detail),
                    cx,
                    move |this, window, cx| {
                        if let Some(browser) = &mut this.network_ui.browser {
                            browser.path.push(Folder {
                                id: object.clone(),
                                name: name.clone(),
                            });
                            this.focus_network_back(window, cx);
                            this.browse_media(cx);
                        }
                    },
                )
                .into_any_element()
            }
            Entry::Item(item) => {
                let Some(resource) = network::media_resource(item) else {
                    return div().into_any_element();
                };
                let url = resource.url.as_str().to_owned();
                let title = display_name(&item.title, tr("Untitled media"));
                let name = title.to_owned();
                let audio = resource
                    .mime_type
                    .as_deref()
                    .is_some_and(|mime| mime.to_ascii_lowercase().starts_with("audio/"))
                    || item
                        .class
                        .as_deref()
                        .is_some_and(|class| class.starts_with("object.item.audioItem"));
                let duration = resource.duration_seconds.map(format_time);
                let kind = if audio { tr("Music") } else { tr("Video") };
                let detail = duration.map_or_else(
                    || kind.to_owned(),
                    |duration| format!("{kind} · {duration}"),
                );
                let row =
                    DisplayRow::new(if audio { "audio-lines" } else { "film" }, title, &detail)
                        .artwork(item.album_art_uri.as_ref().map(Url::as_str));
                self.network_row(id, row, cx, move |this, window, cx| {
                    this.play_network_stream(&url, &name, window, cx);
                })
                .into_any_element()
            }
        }
    }

    fn share_row(&self, share: &Share, position: RowPosition, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme();
        let status = self.network_ui.connecting.get(&share.url);
        let protocol = match share.protocol {
            Protocol::Smb => "SMB",
            Protocol::Afp => "AFP",
            Protocol::Nfs => "NFS",
            Protocol::WebDav => "WebDAV",
            Protocol::Sftp => "SFTP",
        };
        let (detail, action) = match status {
            Some(Load::Failed) => (
                trf("{0} · Could not open this share", &[&protocol]),
                tr("Try Again"),
            ),
            Some(Load::Ready(())) => (
                trf("{0} · Sent to your system", &[&protocol]),
                tr("Connect"),
            ),
            _ => (
                trf("{0} · Add the mounted folder to your library", &[&protocol]),
                tr("Connect"),
            ),
        };
        let description =
            self.network_row_text(DisplayRow::new("folder-open", &share.host_name, &detail), t);
        let control = if let Some(Load::Pending { shown, .. }) = status {
            h_flex()
                .id(position.primary())
                .track_focus(&self.control_handle(&position.primary(), cx))
                .flex_none()
                .gap_2()
                .children(
                    shown.map(|_| spinner(t, ("share-opening", position.index), 14., t.muted)),
                )
                .child(network_text(t, tr("Opening…")))
                .into_any_element()
        } else {
            let share = share.clone();
            self.button(
                position.primary(),
                None,
                action,
                false,
                cx,
                move |this, _, cx| {
                    this.connect_network_share(share.clone(), cx);
                },
            )
            .into_any_element()
        };
        self.network_row_frame(t)
            .child(description)
            .child(control)
            .into_any_element()
    }

    fn radio_row(
        &self,
        station: &RadioStation,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        let country = station.country.as_deref().filter(|text| !text.is_empty());
        let codec = station.codec.as_deref().filter(|text| !text.is_empty());
        let bitrate = (station.bitrate > 0).then(|| trf("{0} kbps", &[&station.bitrate]));
        let detail = country
            .into_iter()
            .chain(codec)
            .chain(bitrate.as_deref())
            .collect::<Vec<_>>()
            .join(" · ");
        let title = display_name(&station.name, tr("Radio station"));
        let name = title.to_owned();
        let row =
            DisplayRow::new("audio-lines", title, &detail).artwork(station.favicon.as_deref());
        let favorite = self.network_ui.favorite_ids.contains(&station.id);
        let saved = station.clone();
        let play = station.clone();
        self.network_row_frame(cx.theme())
            .child(
                self.network_row(position.primary(), row, cx, move |this, window, cx| {
                    if this.play_network_stream(&play.url, &name, window, cx)
                        && let Some(worker) = this.network_ui.worker()
                    {
                        worker.count_click(play.id.clone());
                    }
                }),
            )
            .child(self.button(
                position.secondary(),
                None,
                if favorite {
                    tr("Unfavorite")
                } else {
                    tr("Favorite")
                },
                false,
                cx,
                move |this, window, cx| {
                    this.toggle_radio_favorite(saved.clone(), cx);
                    if this.chosen_by == player_ui::Origin::Keyboard {
                        if let Some(index) = this
                            .network_ui
                            .radio_rows
                            .iter()
                            .position(|station| station.id == saved.id)
                        {
                            let next = RowPosition { index, ..position };
                            this.focus_network_row(index, &next.secondary(), window, cx);
                        } else {
                            this.focus_network_anchor(window, cx);
                        }
                    }
                },
            ))
            .into_any_element()
    }

    fn podcast_row(
        &self,
        result: &SearchResult,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.podcast_choice(
            PodcastSubscription {
                name: result.name.clone(),
                author: result.artist.clone(),
                feed_url: result.feed_url.as_str().to_owned(),
            },
            result.artwork.as_ref().map(Url::as_str),
            position,
            cx,
        )
    }

    fn subscription_row(
        &self,
        saved: &PodcastSubscription,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.podcast_choice(saved.clone(), None, position, cx)
    }

    fn podcast_choice(
        &self,
        podcast: PodcastSubscription,
        artwork: Option<&str>,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        let saved = self
            .network_ui
            .subscription_urls
            .contains(&podcast.feed_url);
        let subscribe = podcast.clone();
        let row = DisplayRow::new(
            "audio-lines",
            display_name(&podcast.name, tr("Podcast")),
            podcast.author.as_deref().unwrap_or(""),
        )
        .artwork(artwork);
        let open = podcast.clone();
        self.network_row_frame(cx.theme())
            .child(
                self.network_row(position.primary(), row, cx, move |this, window, cx| {
                    this.focus_network_back(window, cx);
                    this.open_podcast(open.clone(), cx);
                }),
            )
            .child(self.button(
                position.secondary(),
                None,
                if saved {
                    tr("Unsubscribe")
                } else {
                    tr("Subscribe")
                },
                false,
                cx,
                move |this, window, cx| {
                    this.toggle_subscription(subscribe.clone(), cx);
                    if saved && position.section == "subscription-list" {
                        this.focus_network_anchor(window, cx);
                    }
                },
            ))
            .into_any_element()
    }

    fn episode_row(
        &self,
        episode: &Episode,
        position: RowPosition,
        cx: &Context<Self>,
    ) -> AnyElement {
        let date = episode
            .published_at
            .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
            .map(|date| date.format("%b %-d, %Y").to_string());
        let duration = episode
            .duration_seconds
            .map(|seconds| format_time(seconds as f64));
        let url = episode
            .enclosure
            .as_ref()
            .and_then(|file| network::web_url(file.url.as_str()))
            .map(String::from);
        let unavailable = url.is_none().then_some(tr("No playable episode link"));
        let detail = date
            .as_deref()
            .into_iter()
            .chain(duration.as_deref())
            .chain(unavailable)
            .collect::<Vec<_>>()
            .join(" · ");
        let title = display_name(&episode.title, tr("Untitled episode"));
        let name = title.to_owned();
        let row = DisplayRow::new("audio-lines", title, &detail)
            .artwork(episode.image.as_ref().map(Url::as_str));
        if let Some(url) = url {
            self.network_row(position.primary(), row, cx, move |this, window, cx| {
                this.play_network_stream(&url, &name, window, cx);
            })
            .into_any_element()
        } else {
            let id = position.primary();
            self.network_row_frame(cx.theme())
                .id(id.clone())
                .track_focus(&self.control_handle(&id, cx))
                .child(self.network_row_text(row, cx.theme()))
                .into_any_element()
        }
    }

    fn focus_network_back(&self, window: &mut Window, cx: &App) {
        if self.chosen_by == player_ui::Origin::Keyboard {
            self.control_handle(&"network-back".into(), cx)
                .focus(window);
        }
    }

    fn play_network_stream(
        &mut self,
        url: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(url) = network::web_url(url) else {
            self.error = Some(tr("This item has no web stream Flick can open.").into());
            cx.notify();
            return false;
        };
        self.open_titled_stream(url.into(), title.to_owned(), self.chosen_by, window, cx)
    }

    fn network_row(
        &self,
        id: ElementId,
        row: DisplayRow<'_>,
        cx: &Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let node = A11y::new(id.clone(), A11yRole::Row, row.title)
            .help(row.detail)
            .focus(self.control_handle(&id, cx));
        let button = self
            .network_row_frame(t)
            .flex_1()
            .id(id.clone())
            .relative()
            .cursor_pointer()
            .hover(|style| style.bg(t.control_hover))
            .active(|style| style.bg(t.selection))
            .child(self.network_row_text(row, t))
            .a11y_click(
                node,
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.chosen_by = player_ui::Origin::of(event);
                    on_click(this, window, cx);
                    this.chosen_by = player_ui::Origin::Pointer;
                }),
            );
        self.focusable(button, &id, None, t.radius, (-3., -3.), cx)
    }

    fn network_row_frame(&self, t: &Theme) -> Div {
        h_flex()
            .min_w(px(0.))
            .h_full()
            .w_full()
            .gap_2()
            .px_2()
            .rounded(px(t.radius))
    }

    fn network_row_text(&self, row: DisplayRow<'_>, t: &Theme) -> Div {
        let image = row.artwork.and_then(network::web_url).and_then(|url| {
            self.network_ui
                .artwork
                .borrow_mut()
                .image(url, self.network_ui.worker.as_ref()?)
        });
        let thumbnail = div()
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .size(px(32.))
            .rounded(px(t.radius))
            .overflow_hidden()
            .bg(t.control)
            .child(match image {
                Some(image) => img(image)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => icon(row.icon, 16., t.muted).into_any_element(),
            });
        h_flex()
            .min_w(px(0.))
            .flex_1()
            .gap_3()
            .child(thumbnail)
            .child(
                v_flex()
                    .min_w(px(0.))
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(row.title.to_owned()),
                    )
                    .when(!row.detail.is_empty(), |d| {
                        d.child(network_text(t, row.detail.to_owned()).truncate())
                    }),
            )
    }
}

#[derive(Clone, Copy)]
struct RowPosition {
    section: &'static str,
    index: usize,
    count: usize,
}

impl RowPosition {
    fn primary(self) -> ElementId {
        (self.section, self.index * 2).into()
    }

    fn secondary(self) -> ElementId {
        (self.section, self.index * 2 + 1).into()
    }
}

fn has_secondary(section: &str) -> bool {
    matches!(
        section,
        "radio-stations" | "podcast-results" | "subscription-list"
    )
}

struct DisplayRow<'a> {
    icon: &'static str,
    title: &'a str,
    detail: &'a str,
    artwork: Option<&'a str>,
}

impl<'a> DisplayRow<'a> {
    fn new(icon: &'static str, title: &'a str, detail: &'a str) -> Self {
        Self {
            icon,
            title,
            detail,
            artwork: None,
        }
    }

    fn artwork(mut self, url: Option<&'a str>) -> Self {
        self.artwork = url;
        self
    }
}

/// Small muted text. No `min_w(0)`: in a column, GPUI 0.2.2 then measures
/// truncated text at no width and shows only the ellipsis.
fn network_text(t: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(t.font(12.))
        .text_color(t.muted)
        .child(text.into())
}

fn network_pane() -> Div {
    v_flex().min_h(px(0.)).flex_1().gap_2()
}

fn display_name<'a>(name: &'a str, fallback: &'static str) -> &'a str {
    let name = name.trim();
    if name.is_empty() { fallback } else { name }
}

fn shorten(text: &str, limit: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;
    let mut graphemes = text.graphemes(true);
    let mut short = graphemes.by_ref().take(limit).collect::<String>();
    if graphemes.next().is_some() {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_requests_go_directly_to_ready_including_empty_results() {
        let (send, receive) = tokio::sync::oneshot::channel();
        let now = Instant::now();
        let mut load = Load::start(Some(receive));
        send.send(Ok(Vec::<String>::new())).unwrap();

        assert!(load.poll(now, true));
        assert!(load.get().unwrap().is_empty());
    }

    #[test]
    fn a_visible_spinner_waits_for_its_minimum_before_showing_results() {
        let (send, receive) = tokio::sync::oneshot::channel();
        let mut load = Load::start(Some(receive));
        let Load::Pending { since, .. } = load else {
            panic!()
        };
        let show = since + LOADING_DELAY;

        assert!(!load.poll(show - Duration::from_millis(1), true));
        assert!(load.poll(show, true));
        send.send(Ok(vec![1])).unwrap();
        assert!(!load.poll(show + Duration::from_millis(30), true));
        assert!(load.poll(show + LOADING_MINIMUM, true));
        assert_eq!(load.get(), Some(&vec![1]));
    }

    #[test]
    fn failures_end_the_wait_immediately_and_retry_replaces_the_state() {
        let (send, receive) = tokio::sync::oneshot::channel();
        let mut load = Load::<()>::start(Some(receive));
        let Load::Pending { since, .. } = load else {
            panic!()
        };
        let show = since + LOADING_DELAY;

        assert!(load.poll(show, true));
        send.send(Err(anyhow::anyhow!("loopback request failed")))
            .unwrap();
        assert!(load.poll(show, true));
        assert!(matches!(load, Load::Failed));

        let (send, receive) = tokio::sync::oneshot::channel();
        load = Load::start(Some(receive));
        send.send(Ok(())).unwrap();
        assert!(load.poll(Instant::now(), true));
        assert_eq!(load.get(), Some(&()));
    }

    #[test]
    fn cancel_and_replace_drop_old_replies() {
        let (older, receive) = tokio::sync::oneshot::channel();
        let mut load = Load::start(Some(receive));
        assert!(load.pending());
        load = Load::Canceled;
        assert!(older.send(Ok(1)).is_err());
        assert!(!load.poll(Instant::now(), true));

        let (current, receive) = tokio::sync::oneshot::channel();
        load = Load::start(Some(receive));
        current.send(Ok(2)).unwrap();
        assert!(load.poll(Instant::now(), true));
        assert_eq!(load.get(), Some(&2));
    }

    #[test]
    fn search_labels_keep_graphemes_together() {
        assert_eq!(shorten("千と千尋の神隠し", 3), "千と千…");
        assert_eq!(shorten("🎬 Family Trip 2024 🏖️", 2), "🎬 …");
        assert_eq!(shorten("Phở", 3), "Phở");
        assert_eq!(display_name("   ", "Untitled media"), "Untitled media");
    }
}
