//! Downloads from pasted web links on the Downloads page: video pages through
//! yt-dlp, and HTTPS files, including Internet Archive items.

use super::{
    chrome_ui::{group, notice, row, section_title},
    library_ui::{RING_INSET, Wait, checkbox, redraw_when_due},
    *,
};
use crate::i18n::{tr, trf};
use crate::services::{Tool, ToolInstall};
use flick_core::library::format_bytes;
use flick_fetch::{
    FetchProgress, FetchSource, FetchStage, FetchUpdate, WebLink, archive::ArchiveItem,
    ffmpeg::MissingFfmpeg, ytdlp::MissingYtdlp,
};
use flick_remote::protocol::{FetchPhase, FetchRow};
use gpui::{
    AnyElement, Bounds, Corners, ElementId, FontWeight, Pixels, Rgba, canvas, fill, point, size,
};

/// Link downloads, and an Internet Archive item awaiting file selection.
#[derive(Default)]
pub(super) struct Fetches {
    next_id: u64,
    /// Newest first.
    jobs: Vec<Job>,
    /// The Internet Archive item whose files are being listed.
    listing: Option<String>,
    item: Option<ArchiveItem>,
    chosen: HashSet<usize>,
    /// Installing yt-dlp or FFmpeg for the downloads that need them.
    tools: ToolsState,
}

#[derive(Default)]
enum ToolsState {
    #[default]
    Idle,
    Installing {
        /// Started from Install yt-dlp, which installs FFmpeg after it
        /// when needed; otherwise only FFmpeg.
        ytdlp: bool,
        /// What is downloading now.
        tool: Tool,
        done: u64,
        total: Option<u64>,
    },
    Failed {
        tool: Tool,
        error: String,
    },
}

impl Fetches {
    /// Running link downloads, for the sidebar badge.
    pub(super) fn active(&self) -> usize {
        self.jobs
            .iter()
            .filter(|job| matches!(job.state, JobState::Running | JobState::Cancelling))
            .count()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.jobs.is_empty() && self.listing.is_none() && self.item.is_none()
    }
}

struct Job {
    /// The service's ID for the current attempt. A retry gets a new one, so
    /// a late event from the failed attempt can't touch it.
    id: u64,
    /// The row's ID for elements and focus, kept across retries.
    key: u64,
    title: String,
    source: FetchSource,
    folder: PathBuf,
    progress: FetchProgress,
    saved: Vec<PathBuf>,
    state: JobState,
    removal_epoch: u64,
    /// Started again after failing, and not past starting yet.
    retrying: bool,
    /// A wait with no percentage, such as starting yt-dlp or processing,
    /// shows as one only after the loading delay, and then for at least
    /// the minimum.
    waiting: RefCell<Wait>,
    /// The last percentage the bar showed, kept until a wait's dashes take
    /// over, so the bar never falls back to an empty track.
    last_fraction: Option<f32>,
}

impl Job {
    /// Running, but with no percentage to show.
    fn waiting(&self) -> bool {
        matches!(self.state, JobState::Running | JobState::Cancelling)
            && fetch_fraction(&self.progress).is_none()
    }

    /// Feeds the wait's delay with the job's state, so its clock starts when
    /// the wait does, even while Downloads is off screen, and draws again
    /// when the dashes are due or their minimum ends (a stalled download
    /// gets no other event to redraw it). Returns whether to draw the wait.
    fn wait_shown(&self, cx: &Context<Flick>) -> bool {
        let mut wait = self.waiting.borrow_mut();
        let shown = wait.update(self.waiting());
        redraw_when_due(&mut wait, cx);
        shown
    }
}

#[derive(PartialEq)]
enum JobState {
    Running,
    Cancelling,
    Done,
    Failed(String),
}

impl Job {
    /// Failed only for want of a program Flick can install: yt-dlp, or
    /// FFmpeg where yt-dlp's FFmpeg builds have one for this computer.
    fn needs(&self) -> Option<Tool> {
        let JobState::Failed(error) = &self.state else {
            return None;
        };
        if MissingYtdlp::matches(error) {
            Some(Tool::Ytdlp)
        } else if MissingFfmpeg::matches(error) && flick_fetch::ffmpeg::release_asset().is_some() {
            Some(Tool::Ffmpeg)
        } else {
            None
        }
    }
}

impl Fetches {
    /// Takes in an install's update. Returns the programs now in place whose
    /// waiting rows should start again: those this install was for.
    fn apply_install(&mut self, update: ToolInstall) -> &'static [Tool] {
        let ytdlp = match self.tools {
            ToolsState::Installing { ytdlp, .. } => ytdlp,
            _ => false,
        };
        match update {
            ToolInstall::Progress { tool, done, total } => {
                self.tools = ToolsState::Installing {
                    ytdlp: ytdlp || tool == Tool::Ytdlp,
                    tool,
                    done,
                    total,
                };
                &[]
            }
            ToolInstall::Done => {
                self.tools = ToolsState::Idle;
                if ytdlp {
                    &[Tool::Ytdlp, Tool::Ffmpeg]
                } else {
                    &[Tool::Ffmpeg]
                }
            }
            ToolInstall::Failed { tool, error } => {
                self.tools = ToolsState::Failed { tool, error };
                // yt-dlp is in place even though FFmpeg isn't: downloads
                // that need only yt-dlp can go ahead.
                if ytdlp && tool == Tool::Ffmpeg {
                    &[Tool::Ytdlp]
                } else {
                    &[]
                }
            }
        }
    }

    /// What installs now for a row that needs `needs`: the program being
    /// downloaded, its bytes, and its size. Install yt-dlp brings FFmpeg too.
    fn installing_for(&self, needs: Option<Tool>) -> Option<(Tool, u64, Option<u64>)> {
        match (&self.tools, needs?) {
            (
                &ToolsState::Installing {
                    ytdlp,
                    tool,
                    done,
                    total,
                },
                needs,
            ) if ytdlp || needs == Tool::Ffmpeg => Some((tool, done, total)),
            _ => None,
        }
    }
}

impl Flick {
    /// Starts downloading an http(s) link typed into search, then clears the
    /// field. Returns false for any other text.
    pub(super) fn search_link(&mut self, query: &str, cx: &mut Context<Self>) -> bool {
        let Some(link) = flick_fetch::web_link(query) else {
            return false;
        };
        match link {
            Ok(link) => {
                self.search_input
                    .update(cx, |input, cx| input.set_value("", cx));
                self.query.clear();
                self.search_menu = false;
                self.download_link(link, cx);
            }
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                cx.notify();
            }
        }
        true
    }

    /// Paste Link: a magnet link or a web address from the clipboard.
    pub(super) fn paste_link(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let text = text.trim();
        if text.starts_with("magnet:") {
            self.resolve(flick_torrent::TorrentInput::Magnet(text.to_owned()), cx);
            return;
        }
        match flick_fetch::web_link(text) {
            Some(Ok(link)) => self.download_link(link, cx),
            Some(Err(error)) => self.error = Some(format!("{error:#}")),
            None => self.error = Some(
                tr("Copy a magnet link or a video page address first, then choose Paste Link again.")
                    .into(),
            ),
        }
        cx.notify();
    }

    /// Internet Archive results download over HTTPS after choosing files.
    /// Other results go through the torrent session.
    pub(super) fn download_result(
        &mut self,
        result: &flick_torrent::catalog::SearchResult,
        cx: &mut Context<Self>,
    ) {
        match &result.archive_id {
            Some(identifier) => self.list_archive(identifier.clone(), cx),
            None => self.resolve(result.input(), cx),
        }
    }

    /// A pasted link: the Save to sheet when another machine takes links,
    /// else straight to this Mac.
    fn download_link(&mut self, link: WebLink, cx: &mut Context<Self>) {
        if self.open_link_sheet(&link, cx) {
            return;
        }
        self.download_link_here(link, cx);
    }

    /// Downloads a link on this Mac.
    pub(super) fn download_link_here(&mut self, link: WebLink, cx: &mut Context<Self>) {
        let title = match &link {
            WebLink::Archive(identifier) => return self.list_archive(identifier.clone(), cx),
            WebLink::Page(url) => url.clone(),
        };
        if let Some(source) = link.source() {
            self.start_fetch(title, source, self.download_folder.clone(), cx);
        }
    }

    /// Opens Downloads, pausing playback like a torrent download does.
    fn show_downloads(&mut self, cx: &mut Context<Self>) {
        if self.view == View::Player {
            self.persist();
            self.property("pause", "yes", cx);
        }
        self.view = View::Library;
        self.set_page(Page::Downloads);
        self.error = None;
    }

    fn start_fetch(
        &mut self,
        title: String,
        source: FetchSource,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.show_downloads(cx);
        // The same link to the same folder again: a failed row tries again
        // and a running one carries on, rather than a second row.
        if let Some(job) =
            self.fetches.jobs.iter().find(|job| {
                job.source == source && job.folder == folder && job.state != JobState::Done
            })
        {
            let key = job.key;
            if matches!(job.state, JobState::Failed(_)) {
                match job.needs() {
                    Some(tool) => self.install_tool(tool, cx),
                    None => self.retry_fetch(key, cx),
                }
            }
            cx.notify();
            return;
        }
        let (id, state) = self.send_fetch(&source, &folder);
        self.fetches.jobs.insert(
            0,
            Job {
                id,
                key: id,
                title,
                source,
                folder,
                progress: FetchProgress::default(),
                saved: Vec::new(),
                state,
                removal_epoch: self.library_removal_epoch,
                retrying: false,
                waiting: Default::default(),
                last_fraction: None,
            },
        );
        self.fetches.jobs[0].wait_shown(cx);
        cx.notify();
    }

    /// Asks the service for a download under a new ID.
    fn send_fetch(&mut self, source: &FetchSource, folder: &std::path::Path) -> (u64, JobState) {
        self.fetches.next_id += 1;
        let id = self.fetches.next_id;
        let state = match self.services.send(ServiceCommand::Fetch {
            id,
            source: source.clone(),
            folder: folder.to_owned(),
        }) {
            Ok(()) => JobState::Running,
            Err(error) => JobState::Failed(error),
        };
        (id, state)
    }

    /// Try Again on a failed link download: the row stays where it is and
    /// says "Retrying…" until the new attempt gets going.
    fn retry_fetch(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(job) = self.fetches.jobs.iter().find(|job| job.key == key) else {
            return;
        };
        if !matches!(job.state, JobState::Failed(_)) {
            return;
        }
        let (source, folder) = (job.source.clone(), job.folder.clone());
        let (id, state) = self.send_fetch(&source, &folder);
        let epoch = self.library_removal_epoch;
        if let Some(job) = self.fetches.jobs.iter_mut().find(|job| job.key == key) {
            job.id = id;
            job.state = state;
            job.progress = FetchProgress::default();
            job.saved.clear();
            job.removal_epoch = epoch;
            job.retrying = true;
            job.last_fraction = None;
            *job.waiting.borrow_mut() = Default::default();
            job.wait_shown(cx);
        }
        cx.notify();
    }

    /// Installs yt-dlp, and FFmpeg with it where needed, or only FFmpeg,
    /// for the downloads that failed without them; they start again once
    /// the programs are in place.
    pub(super) fn install_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if matches!(self.fetches.tools, ToolsState::Installing { .. }) {
            return;
        }
        self.fetches.tools = ToolsState::Installing {
            ytdlp: tool == Tool::Ytdlp,
            tool,
            done: 0,
            total: None,
        };
        let command = match tool {
            Tool::Ytdlp => ServiceCommand::InstallYtdlp,
            Tool::Ffmpeg => ServiceCommand::InstallFfmpeg,
        };
        if let Err(error) = self.services.send(command) {
            self.fetches.tools = ToolsState::Failed { tool, error };
        }
        cx.notify();
    }

    pub(super) fn tool_install_event(&mut self, update: ToolInstall, cx: &mut Context<Self>) {
        let ready = self.fetches.apply_install(update);
        let waiting: Vec<u64> = self
            .fetches
            .jobs
            .iter()
            .filter(|job| job.needs().is_some_and(|tool| ready.contains(&tool)))
            .map(|job| job.key)
            .collect();
        for key in waiting {
            self.retry_fetch(key, cx);
        }
        cx.notify();
    }

    fn list_archive(&mut self, identifier: String, cx: &mut Context<Self>) {
        self.show_downloads(cx);
        self.fetches.item = None;
        self.fetches.listing = Some(identifier.clone());
        self.send(ServiceCommand::ResolveArchive(identifier), cx);
        if self.error.is_some() {
            self.fetches.listing = None;
        }
    }

    pub(super) fn fetch_event(&mut self, id: u64, update: FetchUpdate, cx: &mut Context<Self>) {
        let Some(job) = self.fetches.jobs.iter_mut().find(|job| job.id == id) else {
            return;
        };
        match update {
            FetchUpdate::Title(title) => job.title = title,
            FetchUpdate::Progress(progress) => {
                if let Some(fraction) = fetch_fraction(&progress) {
                    job.last_fraction = Some(fraction);
                }
                job.progress = progress;
                // Arms a redraw for when the dashes are due, or for the end
                // of their minimum when the wait just ended.
                job.wait_shown(cx);
                if progress.stage != FetchStage::Starting {
                    job.retrying = false;
                }
            }
            FetchUpdate::Saved(path) => {
                let restore =
                    self.removal_generations.get(&path).copied().unwrap_or(0) <= job.removal_epoch;
                job.saved.push(path.clone());
                if restore {
                    self.library_files_restored([&path]);
                    self.store.data.restore_video(&path);
                    self.library_changed(cx);
                    if let Err(error) = self.store.queue_save() {
                        self.error = Some(trf("Could not save downloaded video: {0}", &[&error]));
                    }
                }
            }
            FetchUpdate::Done => {
                job.state = JobState::Done;
                job.retrying = false;
            }
            FetchUpdate::Failed(error) => {
                job.state = JobState::Failed(error);
                job.retrying = false;
            }
            FetchUpdate::Cancelled => self.fetches.jobs.retain(|job| job.id != id),
        }
    }

    pub(super) fn archive_listed(
        &mut self,
        identifier: String,
        result: Result<ArchiveItem, String>,
    ) {
        if self.fetches.listing.as_deref() != Some(identifier.as_str()) {
            return;
        }
        self.fetches.listing = None;
        match result {
            Ok(item) => {
                self.fetches.chosen = item.preferred().collect();
                self.fetches.item = Some(item);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn download_archive(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.fetches.item.take() else {
            return;
        };
        let mut chosen = self.fetches.chosen.iter().copied().collect::<Vec<_>>();
        chosen.sort_unstable();
        match item.source(chosen) {
            Ok(source) => self.start_fetch(item.title, source, self.download_folder.clone(), cx),
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                self.fetches.item = Some(item);
                cx.notify();
            }
        }
    }

    /// The Internet Archive file chooser and link downloads.
    pub(super) fn link_downloads(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let mut section = v_flex().w_full();
        if self.fetches.listing.is_some() {
            section =
                section.child(notice(&t, false, tr("Reading the Internet Archive item…")).mb_4());
        }
        if let Some(item) = &self.fetches.item {
            section = section
                .child(self.archive_sheet(item, cx))
                .child(div().h(px(28.)));
        }
        if !self.fetches.jobs.is_empty() {
            let rows = self
                .fetches
                .jobs
                .iter()
                .map(|job| self.fetch_row(job, cx))
                .collect();
            section = section
                .child(section_title(&t, tr("Link Downloads")))
                .child(group(&t, rows))
                .child(div().h(px(28.)));
        }
        section
    }

    fn fetch_row(&self, job: &Job, cx: &Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let key = job.key;
        let p = job.progress;
        let waiting = job.wait_shown(cx);
        let needs = job.needs();
        let installing = self.fetches.installing_for(needs);
        let (color, bar, detail) = match &job.state {
            JobState::Failed(_) if let Some((tool, done, total)) = installing => {
                let mut detail = match tool {
                    Tool::Ytdlp => tr("Installing yt-dlp…"),
                    Tool::Ffmpeg => tr("Installing FFmpeg…"),
                }
                .to_owned();
                let bar = match total.filter(|total| *total > 0) {
                    Some(total) => {
                        detail.push_str(&format!(
                            " · {} of {}",
                            format_bytes(done),
                            format_bytes(total)
                        ));
                        Bar::Fraction((done as f32 / total as f32).min(1.))
                    }
                    None => Bar::Waiting,
                };
                (t.accent, bar, detail)
            }
            JobState::Running | JobState::Cancelling => {
                let detail = if job.state == JobState::Cancelling {
                    tr("Cancelling…").to_owned()
                } else if job.retrying && p.stage == FetchStage::Starting {
                    tr("Retrying…").to_owned()
                } else {
                    progress_detail(&p, matches!(job.source, FetchSource::Page(_)))
                };
                let bar = running_bar(&p, job.last_fraction, waiting);
                (t.accent, bar, detail)
            }
            JobState::Done => (
                rgb(0x30b158),
                Bar::Fraction(1.),
                match job.saved.as_slice() {
                    [path] => trf("Saved to {0}", &[&path.display()]),
                    saved => trf(
                        "Saved {0} files to {1}",
                        &[
                            &saved.len(),
                            &saved
                                .first()
                                .and_then(|path| path.parent())
                                .unwrap_or(&job.folder)
                                .display(),
                        ],
                    ),
                },
            ),
            JobState::Failed(_) => (
                t.danger,
                Bar::Fraction(0.),
                tr("Download failed").to_owned(),
            ),
        };
        let playable = job
            .saved
            .iter()
            .find(|path| flick_core::library::is_video(path))
            .cloned();
        let running = matches!(job.state, JobState::Running);
        let failed = matches!(job.state, JobState::Failed(_));
        let row_key = key as usize;
        h_flex()
            .gap_3()
            .px_3()
            .py_2p5()
            // While its program installs, the row is working again, not failed.
            .child(fetch_icon(&t, failed && installing.is_none(), color))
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
                            .child(job.title.clone()),
                    )
                    .child(fetch_bar(&t, bar, color))
                    .child(
                        div()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(detail),
                    )
                    .when_some(
                        match &job.state {
                            _ if installing.is_some() => None,
                            JobState::Failed(_) if let Some(needs) = needs => {
                                Some(match (&self.fetches.tools, needs) {
                                    (ToolsState::Failed { tool, error }, Tool::Ytdlp)
                                        if *tool == needs =>
                                    {
                                        trf("Could not install yt-dlp: {0}", &[error])
                                    }
                                    (ToolsState::Failed { tool, error }, Tool::Ffmpeg)
                                        if *tool == needs =>
                                    {
                                        trf("Could not install FFmpeg: {0}", &[error])
                                    }
                                    (_, Tool::Ytdlp) => tr("Video sites need yt-dlp, a free downloader. Flick can install it for you.")
                                        .to_owned(),
                                    (_, Tool::Ffmpeg) => tr("This video needs FFmpeg, a free tool, to join its video and audio. Flick can install it for you.")
                                        .to_owned(),
                                })
                            }
                            JobState::Failed(error) => Some(error.clone()),
                            _ => None,
                        },
                        |d, error| {
                            d.child(
                                div()
                                    .text_size(t.font(12.))
                                    .text_color(t.danger)
                                    .child(error),
                            )
                        },
                    ),
            )
            .when_some(playable, |d, path| {
                d.child(self.button(
                    ("fetch-play", row_key),
                    Some("play"),
                    tr("Play"),
                    false,
                    cx,
                    move |this, w, cx| this.open(path.clone(), this.chosen_by, w, cx),
                ))
            })
            .when_some(needs.filter(|_| installing.is_none()), |d, tool| {
                let (id, label) = match tool {
                    Tool::Ytdlp => ("fetch-install-ytdlp", tr("Install yt-dlp")),
                    Tool::Ffmpeg => ("fetch-install-ffmpeg", tr("Install FFmpeg")),
                };
                d.child(self.button(
                    (id, row_key),
                    Some("download"),
                    label,
                    true,
                    cx,
                    move |this, _, cx| this.install_tool(tool, cx),
                ))
            })
            .when(failed && needs.is_none(), |d| {
                d.child(self.button(
                    ("fetch-retry", row_key),
                    None,
                    tr("Try Again"),
                    false,
                    cx,
                    move |this, _, cx| this.retry_fetch(key, cx),
                ))
            })
            .child(self.icon_button(
                ("fetch-remove", row_key),
                "x",
                if running {
                    tr("Cancel download")
                } else {
                    tr("Remove from list · keep files")
                },
                cx,
                move |this, _, cx| {
                    let Some(job) = this.fetches.jobs.iter_mut().find(|job| job.key == key) else {
                        return;
                    };
                    match job.state {
                        JobState::Running => {
                            job.state = JobState::Cancelling;
                            let id = job.id;
                            this.send(ServiceCommand::CancelFetch(id), cx);
                        }
                        JobState::Cancelling => {}
                        JobState::Done | JobState::Failed(_) => {
                            this.fetches.jobs.retain(|job| job.key != key);
                            cx.notify();
                        }
                    }
                },
            ))
            .into_any_element()
    }

    /// A link download on another machine, in that machine's section.
    pub(super) fn remote_fetch_row(
        &self,
        machine: &crate::remote_client::MachineTransfers,
        fetch: &FetchRow,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let key = ElementId::from(SharedString::from(format!(
            "remote-fetch-{}-{}",
            gpui::hash(&machine.server_id),
            fetch.id
        )));
        let running = matches!(
            fetch.phase,
            FetchPhase::Resolving | FetchPhase::Downloading | FetchPhase::Merging
        );
        let (tone, fraction, detail) = remote_fetch_detail(fetch, &machine.name);
        // Another machine's phases arrive with each poll, a second or more
        // apart, so a wait seen at all has lasted past the loading delay.
        let bar = fraction.map_or(Bar::Waiting, Bar::Fraction);
        let color = match tone {
            FetchTone::Active => t.accent,
            FetchTone::Done => rgb(0x30b158),
            FetchTone::Failed => t.danger,
            FetchTone::Quiet => t.muted,
        };
        let title = if fetch.title.trim().is_empty() {
            fetch.url.clone()
        } else {
            fetch.title.clone()
        };
        let playable = (fetch.phase == FetchPhase::Done)
            .then(|| fetch.saved.first().cloned())
            .flatten();
        let server = machine.server_id.clone();
        let id = fetch.id;
        h_flex()
            .gap_3()
            .px_3()
            .py_2p5()
            .child(fetch_icon(&t, tone == FetchTone::Failed, color))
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
                            .child(title.clone()),
                    )
                    .child(fetch_bar(&t, bar, color))
                    .child(
                        div()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(detail),
                    )
                    .when_some(fetch.error.clone(), |d, error| {
                        d.child(
                            div()
                                .text_size(t.font(12.))
                                .text_color(t.danger)
                                .child(error),
                        )
                    }),
            )
            .when_some(playable, |d, video| {
                let server = server.clone();
                d.child(self.button(
                    ElementId::NamedChild(Box::new(key.clone()), "play".into()),
                    Some("play"),
                    tr("Play"),
                    false,
                    cx,
                    move |this, w, cx| {
                        let origin = this.chosen_by;
                        this.watch_remote(&server, &video, &title, false, origin, w, cx)
                    },
                ))
            })
            .when(running, |d| {
                d.child(self.icon_button(
                    ElementId::NamedChild(Box::new(key.clone()), "cancel".into()),
                    "x",
                    tr("Cancel download"),
                    cx,
                    move |this, _, cx| {
                        this.remote.fetch_cancel(&this.store.data, &server, id);
                        cx.notify();
                    },
                ))
            })
            .into_any_element()
    }

    fn archive_sheet(&self, item: &ArchiveItem, cx: &Context<Self>) -> Div {
        let t = cx.theme().clone();
        let chosen_size = item
            .files
            .iter()
            .enumerate()
            .filter(|(index, _)| self.fetches.chosen.contains(index))
            .filter_map(|(_, file)| file.size)
            .sum::<u64>();
        let mut rows = vec![
            row(
                &t,
                Some("download"),
                item.title.clone(),
                Some(
                    trf(
                        "{0} videos · {1} selected · downloads over HTTPS from archive.org",
                        &[&(item.files.len()), &(format_bytes(chosen_size))],
                    )
                    .into(),
                ),
                div(),
            )
            .into_any_element(),
        ];
        for (index, file) in item.files.iter().enumerate() {
            let id = ElementId::from(("archive-file", index));
            let el = h_flex()
                .id(id.clone())
                .relative()
                .gap_3()
                .px_3()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.bg(t.selection))
                .child(checkbox(&t, self.fetches.chosen.contains(&index)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(file.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(t.font(12.))
                                .text_color(t.muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(format!(
                                    "{} · {}",
                                    if file.original {
                                        tr("Original")
                                    } else {
                                        tr("Converted by archive.org")
                                    },
                                    file.format
                                )),
                        ),
                )
                .child(
                    div()
                        .text_color(t.muted)
                        .child(file.size.map(format_bytes).unwrap_or_default()),
                )
                .a11y_click(
                    A11y::new(id.clone(), A11yRole::Toggle, &file.name)
                        .checked(self.fetches.chosen.contains(&index))
                        .focus(self.control_handle(&id, cx)),
                    cx.listener(move |this, _, _, cx| {
                        if !this.fetches.chosen.remove(&index) {
                            this.fetches.chosen.insert(index);
                        }
                        cx.notify();
                    }),
                );
            rows.push(
                self.focusable(el, &id, None, t.radius, (-RING_INSET, -RING_INSET), cx)
                    .into_any_element(),
            );
        }
        // The torrent sheet may already show the shared folder field.
        let folder = if self.pending_torrent.is_none() {
            self.text_field(&self.folder_field, cx)
        } else {
            div()
                .text_size(t.font(12.))
                .text_color(t.muted)
                .child(self.download_folder.display().to_string())
        };
        rows.push(
            v_flex()
                .pb_3()
                .child(row(
                    &t,
                    Some("folder-open"),
                    tr("Save to"),
                    None,
                    self.button(
                        "archive-destination",
                        None,
                        tr("Choose…"),
                        false,
                        cx,
                        |this, w, cx| this.choose_download_folder(w, cx),
                    ),
                ))
                .child(div().px_3().child(folder))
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
                        "archive-cancel",
                        None,
                        tr("Cancel"),
                        false,
                        cx,
                        |this, _, cx| {
                            this.fetches.item = None;
                            cx.notify();
                        },
                    ))
                    .child(self.button(
                        "archive-confirm",
                        Some("download"),
                        tr("Download Selected"),
                        true,
                        cx,
                        |this, _, cx| this.download_archive(cx),
                    )),
            )
    }
}

/// A link download's progress bar.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    Fraction(f32),
    /// Working, with no percentage to show (starting, processing, or
    /// verifying), past the loading delay.
    Waiting,
    /// Just started, under the loading delay, with no percentage yet: the
    /// track's space, empty, instead of a bar at 0%.
    Blank,
}

/// A running link download's bar. `dashed` once a wait with no percentage
/// has passed its delay, and while it stays its minimum. Before the dashes,
/// the bar keeps the last percentage it showed, or is full for processing
/// and verifying (every byte is down), and never drops to 0.
fn running_bar(p: &FetchProgress, last: Option<f32>, dashed: bool) -> Bar {
    if dashed {
        return Bar::Waiting;
    }
    if let Some(fraction) = fetch_fraction(p) {
        return Bar::Fraction(fraction);
    }
    match p.stage {
        FetchStage::Processing | FetchStage::Verifying => Bar::Fraction(1.),
        FetchStage::Starting | FetchStage::Downloading => last.map_or(Bar::Blank, Bar::Fraction),
    }
}

/// The share of a link download done, while it is downloading with a known
/// size. Starting, processing, and verifying have none.
fn fetch_fraction(p: &FetchProgress) -> Option<f32> {
    if p.stage != FetchStage::Downloading {
        return None;
    }
    p.total_bytes
        .filter(|total| *total > 0)
        .map(|total| (p.downloaded_bytes as f64 / total as f64).clamp(0., 1.) as f32)
}

/// A link download's icon tile: an alert when it failed.
fn fetch_icon(t: &Theme, failed: bool, color: Rgba) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(40.))
        .rounded(px(t.radius + 2.))
        .bg(t.control)
        .child(icon(
            if failed { "circle-alert" } else { "download" },
            18.,
            color,
        ))
}

/// The bar under a link download's title. A wait with no percentage draws
/// a static dashed track instead of an empty bar that looks stalled; it
/// doesn't move, so it costs no frames.
fn fetch_bar(t: &Theme, bar: Bar, color: Rgba) -> Div {
    let track = div().h(px(4.)).w_full().rounded_full().overflow_hidden();
    match bar {
        Bar::Fraction(fraction) => track.bg(t.control_hover).child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(color),
        ),
        Bar::Waiting => track.child(dashes(Rgba { a: 0.35, ..color }).size_full()),
        Bar::Blank => track,
    }
}

/// One element that paints rounded dashes across its real bounds, however
/// wide the row, instead of a layout node per dash.
fn dashes(color: Rgba) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            for (dash, radii) in dash_quads(bounds) {
                window.paint_quad(fill(dash, color).corner_radii(radii));
            }
        },
    )
}

/// Each dash across `bounds`, with its corner radii. The last dash can be
/// cut short; its radii are clamped to its own size, since `paint_quad`
/// doesn't clamp them and a narrow dash would draw past its corners.
fn dash_quads(bounds: Bounds<Pixels>) -> Vec<(Bounds<Pixels>, Corners<Pixels>)> {
    let (dash, gap) = (px(DASH), px(DASH_GAP));
    let height = bounds.size.height;
    let mut quads = Vec::new();
    let mut x = bounds.origin.x;
    while x < bounds.right() {
        let size = size(dash.min(bounds.right() - x), height);
        quads.push((
            Bounds::new(point(x, bounds.origin.y), size),
            Corners::all(height / 2.).clamp_radii_for_quad_size(size),
        ));
        x += dash + gap;
    }
    quads
}

/// A waiting bar's dash and the gap after it.
const DASH: f32 = 12.;
const DASH_GAP: f32 = 4.;

fn progress_detail(p: &FetchProgress, page: bool) -> String {
    let mut parts = Vec::new();
    if p.file_count > 1 {
        parts.push(trf("File {0} of {1}", &[&p.file_index, &p.file_count]));
    }
    match p.stage {
        FetchStage::Starting if page => parts.push(tr("Starting yt-dlp…").into()),
        FetchStage::Starting => parts.push(tr("Connecting…").into()),
        FetchStage::Processing => parts.push(tr("Processing…").into()),
        FetchStage::Verifying => parts.push(tr("Verifying…").into()),
        FetchStage::Downloading => {
            parts.push(match p.total_bytes {
                Some(total) => format!(
                    "{} of {}",
                    format_bytes(p.downloaded_bytes),
                    format_bytes(total)
                ),
                None => format_bytes(p.downloaded_bytes),
            });
            if let Some(speed) = p.bytes_per_second {
                parts.push(format!("{}/s", format_bytes(speed)));
            }
            if let Some(eta) = p.eta_seconds {
                parts.push(trf("{0} left", &[&format_time(eta as f64)]));
            }
        }
    }
    parts.join(" · ")
}

/// How a remote link download's row is colored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FetchTone {
    Active,
    Done,
    Failed,
    Quiet,
}

/// A remote link download's tone, bar fraction (none while it waits with
/// no percentage), and detail line.
fn remote_fetch_detail(fetch: &FetchRow, machine: &str) -> (FetchTone, Option<f32>, String) {
    match fetch.phase {
        FetchPhase::Resolving => (FetchTone::Active, None, tr("Starting…").into()),
        FetchPhase::Merging => (FetchTone::Active, None, tr("Processing…").into()),
        FetchPhase::Downloading => {
            let fraction = fetch
                .total_bytes
                .filter(|total| *total > 0)
                .map(|total| (fetch.downloaded_bytes as f64 / total as f64).clamp(0., 1.) as f32);
            let mut parts = vec![match fetch.total_bytes {
                Some(total) => format!(
                    "{} of {}",
                    format_bytes(fetch.downloaded_bytes),
                    format_bytes(total)
                ),
                None => format_bytes(fetch.downloaded_bytes),
            }];
            if let Some(speed) = fetch.bytes_per_second {
                parts.push(format!("{}/s", format_bytes(speed)));
            }
            (FetchTone::Active, fraction, parts.join(" · "))
        }
        FetchPhase::Done => (
            FetchTone::Done,
            Some(1.),
            match fetch.saved.len() {
                0 | 1 => trf("Saved on {0}", &[&machine]),
                count => trf("Saved {0} files on {1}", &[&count, &machine]),
            },
        ),
        FetchPhase::Failed => (FetchTone::Failed, Some(0.), tr("Download failed").into()),
        FetchPhase::Cancelled => (FetchTone::Quiet, Some(0.), tr("Cancelled").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows that failed for want of yt-dlp or FFmpeg show the install that
    /// serves them, by the program being fetched, and start again once their
    /// program is in place.
    #[test]
    fn rows_waiting_for_a_program_follow_its_install() {
        let job = |error: String| Job {
            id: 1,
            key: 1,
            title: "clip".into(),
            source: FetchSource::Page("https://www.youtube.com/watch?v=x".into()),
            folder: PathBuf::from("/downloads"),
            progress: FetchProgress::default(),
            saved: Vec::new(),
            state: JobState::Failed(error),
            removal_epoch: 0,
            retrying: false,
            waiting: Default::default(),
            last_fraction: None,
        };
        assert_eq!(job(MissingYtdlp.to_string()).needs(), Some(Tool::Ytdlp));
        // Only where Flick can install FFmpeg; the macOS app carries it.
        assert_eq!(
            job(MissingFfmpeg.to_string()).needs(),
            flick_fetch::ffmpeg::release_asset().map(|_| Tool::Ffmpeg)
        );
        assert_eq!(
            job("yt-dlp: Requested format is not available".into()).needs(),
            None
        );

        let mut fetches = Fetches::default();
        let installing = |ytdlp, tool| ToolsState::Installing {
            ytdlp,
            tool,
            done: 0,
            total: None,
        };
        // Install yt-dlp serves both kinds of row, and names FFmpeg while
        // fetching it.
        fetches.tools = installing(true, Tool::Ytdlp);
        assert_eq!(
            fetches.installing_for(Some(Tool::Ytdlp)),
            Some((Tool::Ytdlp, 0, None))
        );
        assert_eq!(fetches.installing_for(None), None);
        let progress = ToolInstall::Progress {
            tool: Tool::Ffmpeg,
            done: 5,
            total: Some(10),
        };
        assert!(fetches.apply_install(progress).is_empty());
        for needs in [Tool::Ytdlp, Tool::Ffmpeg] {
            assert_eq!(
                fetches.installing_for(Some(needs)),
                Some((Tool::Ffmpeg, 5, Some(10)))
            );
        }
        assert_eq!(
            fetches.apply_install(ToolInstall::Done),
            [Tool::Ytdlp, Tool::Ffmpeg]
        );
        assert!(matches!(fetches.tools, ToolsState::Idle));

        // Install FFmpeg alone leaves rows waiting for yt-dlp as they are.
        fetches.tools = installing(false, Tool::Ffmpeg);
        assert_eq!(fetches.installing_for(Some(Tool::Ytdlp)), None);
        assert!(fetches.installing_for(Some(Tool::Ffmpeg)).is_some());
        assert_eq!(fetches.apply_install(ToolInstall::Done), [Tool::Ffmpeg]);

        // FFmpeg failing after yt-dlp: rows that need only yt-dlp go ahead.
        fetches.tools = installing(true, Tool::Ffmpeg);
        let failed = ToolInstall::Failed {
            tool: Tool::Ffmpeg,
            error: "checksum".into(),
        };
        assert_eq!(fetches.apply_install(failed), [Tool::Ytdlp]);
        assert!(matches!(
            fetches.tools,
            ToolsState::Failed {
                tool: Tool::Ffmpeg,
                ..
            }
        ));
        fetches.tools = installing(true, Tool::Ytdlp);
        let failed = ToolInstall::Failed {
            tool: Tool::Ytdlp,
            error: "offline".into(),
        };
        assert!(fetches.apply_install(failed).is_empty());
    }

    #[test]
    fn remote_fetch_rows_describe_each_phase() {
        let mut fetch = FetchRow {
            phase: FetchPhase::Downloading,
            downloaded_bytes: 50,
            total_bytes: Some(200),
            bytes_per_second: Some(10),
            ..Default::default()
        };
        let (tone, fraction, detail) = remote_fetch_detail(&fetch, "Mac mini");
        assert_eq!(tone, FetchTone::Active);
        assert!((fraction.unwrap() - 0.25).abs() < 1e-6);
        assert_eq!(
            detail,
            format!(
                "{} of {} · {}/s",
                format_bytes(50),
                format_bytes(200),
                format_bytes(10)
            )
        );
        fetch.phase = FetchPhase::Done;
        fetch.saved = vec!["a".into(), "b".into()];
        assert_eq!(
            remote_fetch_detail(&fetch, "Mac mini"),
            (
                FetchTone::Done,
                Some(1.),
                "Saved 2 files on Mac mini".into()
            )
        );
        fetch.phase = FetchPhase::Failed;
        assert_eq!(remote_fetch_detail(&fetch, "Mac mini").0, FetchTone::Failed);
        fetch.phase = FetchPhase::Resolving;
        // Waits with no percentage draw no empty bar.
        assert_eq!(
            remote_fetch_detail(&fetch, "Mac mini"),
            (FetchTone::Active, None, "Starting…".into())
        );
        fetch.phase = FetchPhase::Merging;
        assert_eq!(remote_fetch_detail(&fetch, "Mac mini").1, None);
        fetch.phase = FetchPhase::Downloading;
        fetch.total_bytes = None;
        assert_eq!(remote_fetch_detail(&fetch, "Mac mini").1, None);
    }

    /// The bar never falls to a false 0%: before a wait's dashes show it
    /// keeps the last percentage, or is full once the bytes are all down
    /// (yt-dlp's `finished` line and HTTP's Verifying), and after the wait
    /// it shows the new percentage.
    #[test]
    fn the_bar_keeps_its_place_during_and_after_a_wait() {
        let mut p = FetchProgress {
            stage: FetchStage::Downloading,
            downloaded_bytes: 60,
            total_bytes: Some(120),
            ..Default::default()
        };
        assert_eq!(running_bar(&p, None, false), Bar::Fraction(0.5));
        // Just started, nothing shown yet: blank, not a 0% bar.
        let start = FetchProgress::default();
        assert_eq!(running_bar(&start, None, false), Bar::Blank);
        // A stall loses the size under the delay: the last percentage stays.
        p.total_bytes = None;
        assert_eq!(running_bar(&p, Some(0.5), false), Bar::Fraction(0.5));
        // Past the delay: dashes.
        assert_eq!(running_bar(&p, Some(0.5), true), Bar::Waiting);
        // Downloaded = total, then processing or verifying: full, never 0.
        for stage in [FetchStage::Processing, FetchStage::Verifying] {
            let done = FetchProgress {
                stage,
                downloaded_bytes: 120,
                total_bytes: Some(120),
                ..Default::default()
            };
            assert_eq!(
                running_bar(&done, None, false),
                Bar::Fraction(1.),
                "{stage:?}"
            );
            assert_eq!(running_bar(&done, Some(0.98), false), Bar::Fraction(1.));
            assert_eq!(running_bar(&done, Some(0.98), true), Bar::Waiting);
        }
        // Leaving the wait: dashes only while held for their minimum (a
        // redraw is armed for its end), then the real percentage.
        p.total_bytes = Some(120);
        p.downloaded_bytes = 90;
        assert_eq!(running_bar(&p, Some(0.75), true), Bar::Waiting);
        assert_eq!(running_bar(&p, Some(0.75), false), Bar::Fraction(0.75));
    }

    #[test]
    fn link_downloads_have_a_percentage_only_while_downloading_a_known_size() {
        let mut progress = FetchProgress {
            stage: FetchStage::Downloading,
            downloaded_bytes: 30,
            total_bytes: Some(120),
            ..Default::default()
        };
        assert_eq!(fetch_fraction(&progress), Some(0.25));
        progress.total_bytes = Some(0);
        assert_eq!(fetch_fraction(&progress), None);
        progress.total_bytes = Some(120);
        for stage in [
            FetchStage::Starting,
            FetchStage::Processing,
            FetchStage::Verifying,
        ] {
            progress.stage = stage;
            assert_eq!(fetch_fraction(&progress), None, "{stage:?}");
        }
    }

    /// A last dash cut narrower than the bar is tall keeps its corners
    /// inside itself; whole dashes stay fully rounded.
    #[test]
    fn the_last_dash_is_rounded_within_its_own_size() {
        // 97 wide: six whole dashes, then one 1 px wide at x = 96.
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(97.), px(4.)));
        let quads = dash_quads(bounds);
        assert_eq!(quads.len(), 7);
        for (dash, radii) in &quads {
            let most = dash.size.width.min(dash.size.height) / 2.;
            for radius in [
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ] {
                assert!(radius <= most, "{radius:?} past {most:?} on {dash:?}");
            }
            assert!(dash.right() <= bounds.right());
        }
        let (first, radii) = quads[0];
        assert_eq!(first.size, size(px(DASH), px(4.)));
        assert_eq!(radii, Corners::all(px(2.)));
        let (last, radii) = quads[6];
        assert_eq!(last.origin.x, px(10. + 96.));
        assert_eq!(last.size.width, px(1.));
        assert_eq!(radii, Corners::all(px(0.5)));
    }
}
