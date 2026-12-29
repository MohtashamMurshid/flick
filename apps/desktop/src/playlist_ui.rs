use crate::i18n::{tr, trf};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, ensure};
use flick_core::playlist::{self, Location};
use gpui::{Context, Window};

use super::{Flick, player_ui::Origin};

pub(super) struct OpenFile {
    pub path: PathBuf,
    pub queued: Option<u64>,
}

#[derive(Default)]
pub(super) struct PlaybackStart {
    pub resume: f64,
    pub streaming: bool,
    pub queued: Option<u64>,
}

pub(super) fn is_playlist(path: &Path) -> bool {
    playlist::Format::from_path(path).is_some()
}

impl Flick {
    pub(super) fn playing_title(&self) -> String {
        let Some(source) = self.source() else {
            return String::new();
        };
        self.queue
            .playing()
            .and_then(|item| item.entry.title.clone())
            .or_else(|| {
                let path = source.local_path()?;
                self.store.data.video(path).map(|video| video.title.clone())
            })
            .unwrap_or_else(|| source.title())
    }

    pub(super) fn open_queue_item(
        &mut self,
        index: usize,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.quitting {
            return;
        }
        let Some(item) = self.queue.items().get(index).cloned() else {
            return;
        };
        match &item.entry.location {
            Location::File(path) => self.open_local(
                OpenFile {
                    path: path.clone(),
                    queued: Some(item.id),
                },
                origin,
                window,
                cx,
            ),
            Location::Url(url) => {
                let Some((scheme, _)) = url.split_once("://") else {
                    return;
                };
                if !crate::streams::is_queueable_scheme(scheme) {
                    self.error = Some(trf(
                        "Flick cannot play {0} links from a playlist.",
                        &[&scheme],
                    ));
                    cx.notify();
                    return;
                }
                self.open_stream_entry(url.clone(), Some(&item), origin, window, cx);
            }
        }
    }

    pub(super) fn open_playlist(
        &mut self,
        path: PathBuf,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = self.open_generation;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&path).context(tr("Read playlist"))?;
                    let playlist = playlist::parse(&path, &bytes)?;
                    ensure!(
                        !playlist.entries.is_empty(),
                        tr("The playlist has no entries.")
                    );
                    anyhow::Ok(playlist)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.open_generation {
                    return;
                }
                let pending = this.take_pending_queue_for(generation);
                match result {
                    Ok(playlist) => {
                        let before = super::OpenProgress {
                            attempts: this.open_attempts,
                            generation,
                        };
                        let entry0_is_stream = matches!(
                            playlist.entries.first().map(|entry| &entry.location),
                            Some(Location::Url(_))
                        );
                        this.queue.replace_entries(playlist.entries);
                        this.open_queue_item(0, origin, window, cx);
                        if let Some(pending) = pending {
                            super::continue_pending_queue(
                                &mut this.pending_queue,
                                &mut this.queue,
                                pending,
                                entry0_is_stream,
                                before,
                                super::OpenProgress {
                                    attempts: this.open_attempts,
                                    generation: this.open_generation,
                                },
                            );
                        }
                    }
                    Err(error) => {
                        this.error = Some(trf(
                            "Could not open playlist. {0}",
                            &[&format_args!("{:#}", error)],
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn save_playlist(&mut self, window: &Window, cx: &mut Context<Self>) {
        let playlist = self.queue.as_playlist();
        if playlist.entries.is_empty() {
            return;
        }
        let receiver = cx.prompt_for_new_path(&self.download_folder, Some("Playlist.m3u8"));
        cx.spawn_in(window, async move |this, cx| {
            let result = match receiver.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() {
                        path.set_extension("m3u8");
                    }
                    cx.background_executor()
                        .spawn(async move {
                            std::fs::write(&path, playlist::write_m3u8(&playlist, path.parent()))
                                .map_err(|error| trf("Could not save the playlist. {0}", &[&error]))
                        })
                        .await
                }
                Ok(Ok(None)) => return,
                _ => Err(tr("The save picker could not open.").into()),
            };
            let _ = this.update_in(cx, |this, _, cx| {
                match result {
                    Ok(()) => this.show_status(tr("Playlist saved")),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
