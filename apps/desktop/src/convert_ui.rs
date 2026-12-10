//! Convert / Save, as in VLC: the playing video or stream into another
//! format, with libmpv's encoder on its own thread (see
//! `playback::encode`). On macOS the video profiles use VideoToolbox's
//! hardware encoders, so a conversion runs many times faster than real
//! time with little CPU.

use super::*;
use crate::i18n::{tr, trf};
use anyhow::Context as _;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// What to convert to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// H.264 video and AAC sound in MP4: plays everywhere.
    #[default]
    H264,
    /// H.265 video and AAC sound in MP4: about half the size.
    Hevc,
    /// VP9 video and Opus sound in WebM, for the web.
    Vp9,
    /// ProRes 422 and PCM in MOV, for editing.
    ProRes,
    /// Sound alone, AAC in M4A.
    Aac,
    /// Sound alone, MP3.
    Mp3,
    /// Sound alone, lossless FLAC.
    Flac,
}

impl Profile {
    pub const ALL: [Self; 7] = [
        Self::H264,
        Self::Hevc,
        Self::Vp9,
        Self::ProRes,
        Self::Aac,
        Self::Mp3,
        Self::Flac,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::H264 => "H.264 MP4",
            Self::Hevc => "HEVC MP4",
            Self::Vp9 => "VP9 WebM",
            Self::ProRes => "ProRes MOV",
            Self::Aac => tr("AAC audio"),
            Self::Mp3 => tr("MP3 audio"),
            Self::Flac => tr("FLAC audio"),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::H264 | Self::Hevc => "mp4",
            Self::Vp9 => "webm",
            Self::ProRes => "mov",
            Self::Aac => "m4a",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
        }
    }

    /// libmpv's encoding options. macOS uses VideoToolbox's hardware
    /// encoders and Apple's AAC encoder; elsewhere x264, x265, and
    /// FFmpeg's AAC.
    pub fn options(self) -> Vec<(&'static str, &'static str)> {
        let mac = cfg!(target_os = "macos");
        let aac = if mac { "aac_at" } else { "aac" };
        match self {
            Self::H264 => vec![
                ("ovc", if mac { "h264_videotoolbox" } else { "libx264" }),
                (
                    "ovcopts",
                    if mac {
                        "b=8M,profile=high"
                    } else {
                        "preset=fast,crf=21"
                    },
                ),
                ("oac", aac),
                ("oacopts", "b=192k"),
            ],
            Self::Hevc => vec![
                ("ovc", if mac { "hevc_videotoolbox" } else { "libx265" }),
                (
                    "ovcopts",
                    if mac {
                        "b=5M,tag=hvc1"
                    } else {
                        "preset=fast,crf=26"
                    },
                ),
                ("oac", aac),
                ("oacopts", "b=192k"),
            ],
            Self::Vp9 => vec![
                ("ovc", "libvpx-vp9"),
                ("ovcopts", "crf=32,b=0,deadline=good,cpu-used=4,row-mt=1"),
                ("oac", "libopus"),
                ("oacopts", "b=128k"),
            ],
            Self::ProRes => vec![
                (
                    "ovc",
                    if mac {
                        "prores_videotoolbox"
                    } else {
                        "prores_ks"
                    },
                ),
                ("oac", "pcm_s16le"),
            ],
            Self::Aac => vec![("vid", "no"), ("oac", aac), ("oacopts", "b=256k")],
            Self::Mp3 => vec![("vid", "no"), ("oac", "libmp3lame"), ("oacopts", "b=320k")],
            Self::Flac => vec![("vid", "no"), ("oac", "flac")],
        }
    }
}

/// A conversion running on its own thread.
pub struct ConvertJob {
    pub output: PathBuf,
    /// Percent done, as f64 bits.
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
    pub started: Instant,
    live: bool,
}

impl ConvertJob {
    pub fn start(input: String, output: PathBuf, profile: Profile) -> anyhow::Result<Self> {
        #[cfg(target_os = "macos")]
        let live = crate::capture_mac::is_capture(&input);
        #[cfg(not(target_os = "macos"))]
        let live = false;
        let progress = Arc::new(AtomicU64::new(0f64.to_bits()));
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (thread_progress, thread_cancel, thread_result, thread_output) = (
            progress.clone(),
            cancel.clone(),
            result.clone(),
            output.clone(),
        );
        std::thread::Builder::new()
            .name("flick-convert".into())
            .spawn(move || {
                let options = profile.options();
                let outcome = crate::playback::encode(
                    &input,
                    &thread_output,
                    &options,
                    &thread_cancel,
                    &mut |percent| {
                        thread_progress.store(percent.to_bits(), Ordering::Relaxed);
                    },
                )
                .map_err(|error| format!("{error:#}"));
                *thread_result.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            })
            .context(tr("Start the conversion"))?;
        Ok(Self {
            output,
            progress,
            cancel,
            result,
            started: Instant::now(),
            live,
        })
    }

    pub fn progress(&self) -> f64 {
        f64::from_bits(self.progress.load(Ordering::Relaxed))
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// The outcome, once the thread has finished.
    pub fn finished(&self) -> Option<Result<(), String>> {
        self.result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Flick {
    /// What a conversion reads: the local file or the stream's address.
    pub(super) fn convert_input(&self) -> Option<String> {
        match self.source()? {
            Source::Local(path) => path.to_str().map(str::to_owned),
            Source::Stream { url, .. } => Some(url.clone()),
            // A remote video needs the server's token, which libmpv's
            // encoder isn't given; keep a copy first.
            Source::Remote(_) => None,
        }
    }

    /// What a browser that opens the stream's link shows: the video's
    /// title, and the codecs that decide whether it can play the file as it
    /// is. Browsers play a file's first audio track, so that one counts.
    pub(super) fn browser_page(&self) -> flick_cast::BrowserPage {
        let codec = |kind: &str| {
            self.snapshot
                .tracks
                .iter()
                .find(|track| {
                    track.kind == kind && !track.albumart && track.external_path.is_none()
                })
                .map(|track| track.codec.clone().unwrap_or_default())
        };
        let source = self.source();
        let title = source
            .and_then(Source::local_path)
            .and_then(|path| self.store.data.video(path))
            .map(|video| video.title.clone())
            .or_else(|| source.map(Source::title))
            .unwrap_or_default();
        flick_cast::BrowserPage {
            title,
            video_codec: codec("video"),
            audio_codec: codec("audio"),
            converted: None,
        }
    }

    /// Streams the playing file as it is.
    pub(super) fn start_stream(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        match crate::stream_out::StreamOut::start(path, self.browser_page()) {
            Ok(stream) => {
                self.stream_out = Some(stream);
                self.show_status(tr("Streaming; copy the link to another device"));
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    /// Streams `input` converted, from the current moment, once its first
    /// segment is ready.
    pub(super) fn start_converted_stream(&mut self, input: String, cx: &mut Context<Self>) {
        let from = self.snapshot.position;
        let title = self.browser_page().title;
        self.stream_out = None;
        self.show_status(tr("Starting the converted stream"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let started =
                cx.background_executor()
                    .spawn(async move {
                        crate::stream_out::StreamOut::start_converted(&input, from, title)
                    })
                    .await;
            let _ = this.update(cx, |this, cx| {
                match started {
                    Ok(stream) => {
                        this.stream_out = Some(stream);
                        this.show_status(tr(
                            "Streaming, converted; copy the link to another device",
                        ));
                    }
                    Err(error) => this.error = Some(format!("{error:#}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks where to save, then converts the playing video.
    pub(super) fn choose_convert_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.convert_input() else {
            self.error = Some(
                tr("Videos from another Flick can't be converted directly. Keep a copy on this computer first.")
                    .into(),
            );
            cx.notify();
            return;
        };
        let profile = self.convert_profile;
        let title = self.source().map(Source::title).unwrap_or_default();
        let stem = std::path::Path::new(&title)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or(title);
        let name = format!("{stem} (converted).{}", profile.extension());
        let folder = self
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .map(std::path::Path::to_path_buf)
            .or_else(|| {
                directories::UserDirs::new().and_then(|dirs| dirs.video_dir().map(Into::into))
            })
            .unwrap_or_else(std::env::temp_dir);
        let receiver = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(output))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.path.as_deref() == Some(output.as_path()) {
                    this.error = Some(tr("Choose another file; this one is playing.").into());
                } else {
                    match ConvertJob::start(input, output, profile) {
                        Ok(job) => this.convert = Some(job),
                        Err(error) => this.error = Some(format!("{error:#}")),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reports a finished conversion. Returns true while one runs, so the
    /// panel's progress keeps redrawing.
    pub(super) fn follow_convert(&mut self) -> bool {
        let Some(job) = &self.convert else {
            return false;
        };
        let Some(outcome) = job.finished() else {
            return true;
        };
        let name = job
            .output
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let seconds = job.started.elapsed().as_secs_f64();
        self.convert = None;
        match outcome {
            Ok(()) => self.show_status(trf(
                "Saved {0} in {1} s",
                &[&name, &format_args!("{:.0}", seconds)],
            )),
            Err(error) if error.contains("cancelled") => {
                self.show_status(tr("Conversion cancelled"))
            }
            Err(error) => self.error = Some(error),
        }
        true
    }

    pub(super) fn convert_panel(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        if let Some(job) = &self.convert {
            let name = job
                .output
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let percent = job.progress();
            return panel
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(trf("Converting to {0}", &[&name])),
                )
                .when(!job.live, |panel| {
                    panel.child(
                        div()
                            .mx_2()
                            .my_1()
                            .h(px(4.))
                            .rounded_full()
                            .bg(t.border)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(t.accent)
                                    .w(relative((percent / 100.) as f32)),
                            ),
                    )
                })
                .child(
                    h_flex()
                        .px_2()
                        .justify_between()
                        .text_size(t.font(12.))
                        .text_color(t.muted)
                        .when(!job.live, |row| row.child(format!("{percent:.0}%")))
                        .child(self.button(
                            "convert-cancel",
                            Some("x"),
                            if job.live { tr("Stop") } else { tr("Cancel") },
                            false,
                            cx,
                            |this, _, cx| {
                                if let Some(job) = &this.convert {
                                    job.cancel();
                                }
                                cx.notify();
                            },
                        )),
                );
        }
        let mut profiles = div().px_1().pb_1().flex().flex_wrap().gap_1();
        for profile in Profile::ALL {
            profiles = profiles.child(self.button(
                ("convert-profile", profile as usize),
                None,
                profile.label(),
                self.convert_profile == profile,
                cx,
                move |this, _, cx| {
                    this.convert_profile = profile;
                    cx.notify();
                },
            ));
        }
        panel = panel
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_1()
                    .text_size(t.font(11.))
                    .text_color(t.muted)
                    .child(tr("Format")),
            )
            .child(profiles)
            .child(
                div()
                    .px_2()
                    .pb_1()
                    .text_size(t.font(12.))
                    .text_color(t.muted)
                    .child(if cfg!(target_os = "macos") {
                        tr("H.264, HEVC, and ProRes use this Mac's hardware encoder.")
                    } else {
                        tr("Converting runs in the background while you watch.")
                    }),
            );
        panel = panel.child(h_flex().px_1().pt_1().child(self.button(
            "convert-save",
            Some("download"),
            tr("Save As…"),
            true,
            cx,
            |this, window, cx| this.choose_convert_output(window, cx),
        )));
        // Streaming to the network, as VLC's Stream: the file as it is, or
        // converted as it plays.
        let Some(input) = self.convert_input() else {
            return panel;
        };
        #[cfg(target_os = "macos")]
        if crate::capture_mac::is_capture(&input) {
            return panel;
        }
        let path = self.path.clone();
        panel = panel.child(
            div()
                .px_2()
                .pt_3()
                .pb_1()
                .text_size(t.font(11.))
                .text_color(t.muted)
                .child(tr("Stream on this network")),
        );
        match &self.stream_out {
            Some(stream) => {
                let url = stream.urls.first().cloned().unwrap_or_default();
                let copied = url.clone();
                let kind = if stream.converted {
                    tr("Converting to H.264 as it streams")
                } else {
                    tr("The file as it is, with seeking")
                };
                panel
                    .child(
                        div()
                            .px_2()
                            .text_size(t.font(11.))
                            .text_color(t.muted)
                            .child(kind),
                    )
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(t.font(12.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(url),
                    )
                    .child(
                        h_flex()
                            .px_1()
                            .gap_1()
                            .child(self.button(
                                "stream-copy",
                                Some("copy"),
                                tr("Copy Link"),
                                false,
                                cx,
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copied.clone(),
                                    ));
                                },
                            ))
                            .child(self.button(
                                "stream-stop",
                                Some("x"),
                                tr("Stop"),
                                false,
                                cx,
                                |this, _, cx| {
                                    this.stream_out = None;
                                    this.show_status(tr("Stopped streaming"));
                                    cx.notify();
                                },
                            )),
                    )
            }
            None => {
                let mut buttons = h_flex().px_1().gap_1();
                if let Some(path) = path {
                    buttons = buttons.child(self.button(
                        "stream-start",
                        Some("share-2"),
                        tr("Start Streaming"),
                        false,
                        cx,
                        move |this, _, cx| this.start_stream(&path, cx),
                    ));
                }
                buttons = buttons.child(self.button(
                    "stream-converted",
                    Some("share-2"),
                    tr("Stream Converted"),
                    false,
                    cx,
                    move |this, _, cx| this.start_converted_stream(input.clone(), cx),
                ));
                panel
                    .child(
                        div()
                            .px_2()
                            .pb_1()
                            .text_size(t.font(12.))
                            .text_color(t.muted)
                            .child(
                                tr("A link VLC, a browser, or a TV on this network can play. Converted streams H.264 for devices that can't play this file."),
                            ),
                    )
                    .child(buttons)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_names_an_encoder_and_an_extension() {
        for profile in Profile::ALL {
            let options = profile.options();
            assert!(
                options.iter().any(|(name, _)| *name == "oac"),
                "{profile:?} has no audio encoder"
            );
            let video = options.iter().any(|(name, _)| *name == "ovc");
            let sound_only = options.contains(&("vid", "no"));
            assert!(video != sound_only, "{profile:?}");
            assert!(!profile.extension().is_empty());
        }
    }
}
