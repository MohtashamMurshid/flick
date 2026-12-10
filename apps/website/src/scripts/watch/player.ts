// The player screen: Flick's player over the page, playing one video from
// the server. The original file when this browser can play it; otherwise,
// or when it fails, a quality the server converts while you watch.

import { FlickPlayer, PlaybackError, formatTime } from "../../player/flick-player.js";
import type { Choice, Subtitle } from "../../player/flick-player.js";
import { QUALITY_LABELS, canPlay, defaultQuality } from "./codecs";
import { Server, ServerError, type Library, type Quality, type Video } from "./server";
import { displayTitle, episodeLabel, episodeTitle, h, languageName } from "./ui";

/** Saved progress every this often while playing. */
const SAVE_EVERY_MS = 10_000;
/** Closer than this to the end counts as watched. */
const FINISHED_WITHIN = 30;
/** A saved position earlier than this starts from the beginning. */
const RESUME_AFTER = 10;

const loadHls = () => import("hls.js/light").then((module) => module.default);

export interface PlayerContext {
  server: Server;
  library: Library;
  video: Video;
  onClose: () => void;
  onSignedOut: () => void;
}

/** SubRip to WebVTT: a header, and dots before milliseconds. */
function srtToVtt(text: string): string {
  const body = text
    .replace(/^\uFEFF/, "")
    .replace(/\r\n?/g, "\n")
    .replace(/(\d\d:\d\d:\d\d),(\d\d\d)/g, "$1.$2");
  return `WEBVTT\n\n${body}`;
}

function trackLabel(language: string | null, title: string | null, fallback: string): string {
  const name = languageName(language);
  if (name && title && title.toLowerCase() !== name.toLowerCase()) return `${name} – ${title}`;
  return title || name || fallback;
}

function channelLabel(channels: number): string | undefined {
  return { 1: "Mono", 2: "Stereo", 6: "5.1", 8: "7.1" }[channels];
}

/** Opens the player for `context.video`; returns a function that closes it. */
export function openPlayer(context: PlayerContext): () => void {
  const { server, library, video } = context;
  const root = h("div", { class: "w-player" });
  document.body.append(root);
  document.body.classList.add("w-playing");
  const title = video.episode
    ? `${video.episode.show} · ${episodeLabel(video)}${episodeTitle(video).startsWith("Episode ") ? "" : ` · ${episodeTitle(video)}`}`
    : displayTitle(video);
  const player = new FlickPlayer(root, {
    title,
    onBack: context.onClose,
    loadHls,
    // After it started: a lost connection, or a file that went away.
    onFailure: (error) => showProblem(error),
    // Stuck loading: say so if the server stopped answering.
    onStall: () => {
      Server.hello(server.address).catch(() => !closed && showProblem(new ServerError("unreachable", 0)));
    },
  });
  const media = player.video;
  const probe = document.createElement("video");
  const blobs: string[] = [];

  let quality: Quality = "original";
  let audio = 0;
  let closed = false;
  let lastSaved = 0;
  let started = false;

  const qualities = library.qualities;
  const fallback = video.complete ? defaultQuality(video, qualities) : null;
  const verdict = canPlay(video, probe);

  const resumeAt = (() => {
    const resume = video.resume;
    const duration = video.duration || resume?.duration || 0;
    if (!resume || resume.finished || resume.position < RESUME_AFTER) return 0;
    if (duration && resume.position > duration - FINISHED_WITHIN) return 0;
    return resume.position;
  })();

  const save = (keepalive = false) => {
    if (!started || closed && !keepalive) return;
    const duration = Number.isFinite(media.duration) && media.duration > 0 ? media.duration : video.duration;
    const position = media.currentTime;
    if (!duration || position < 1) return;
    lastSaved = Date.now();
    const finished = media.ended || position > duration - FINISHED_WITHIN;
    server.saveProgress(video.id, { position, duration, finished }, keepalive).catch(() => {
      // The next save tries again.
    });
    video.resume = { position, duration, finished, updated: Math.floor(Date.now() / 1000) };
  };

  const describe = () => {
    player.setStatus(quality === "original" ? "" : `Converted to ${QUALITY_LABELS[quality]} for this browser`);
  };

  const showProblem = (problem: unknown) => {
    if (closed) return;
    const actions = [
      { label: "Try Again", primary: true, onSelect: () => start(media.currentTime || resumeAt) },
      { label: "Back to Library", onSelect: context.onClose },
    ];
    if (problem instanceof ServerError && problem.status === 401) {
      player.showMessage("This browser is no longer paired with that Flick. Pair again with a new code.", [
        { label: "Pair Again", primary: true, onSelect: context.onSignedOut },
      ]);
      return;
    }
    if (problem instanceof ServerError && problem.status === 0) {
      player.showMessage(`Couldn't reach ${library.server_name}. Check that this device is on Tailscale and that Flick is running there.`, actions);
      return;
    }
    if (problem instanceof PlaybackError) {
      if (problem.status === 409) {
        player.showMessage("This video is still downloading on the server. Try again once it finishes.", actions);
      } else if (problem.status === 503) {
        player.showMessage(`${library.server_name} is converting other videos right now. Try again in a moment.`, actions);
      } else if (problem.kind === "network") {
        player.showMessage(`The connection to ${library.server_name} was lost.`, actions);
      } else {
        player.showMessage(
          fallback
            ? "This video couldn't play in this browser, even converted."
            : "This browser can't play this video, and the server can't convert it: FFmpeg isn't installed there.",
          actions,
        );
      }
      return;
    }
    player.showMessage(problem instanceof Error ? problem.message : "Something went wrong.", actions);
  };

  const syncMenus = () => {
    const items: Choice<Quality>[] = [];
    if (verdict !== "no" || quality === "original") {
      items.push({ id: "original", label: "Original", detail: video.height ? `${video.height}p` : undefined });
    }
    if (video.complete) {
      for (const tier of qualities) {
        if (tier !== "original") items.push({ id: tier, label: QUALITY_LABELS[tier] });
      }
    }
    player.setQualities(items, quality, (choice) => {
      quality = choice;
      start(media.currentTime);
    });
    const tracks = video.audio_tracks;
    if (quality !== "original" && tracks.length > 1) {
      player.setAudioTracks(
        tracks.map((track) => ({
          id: track.track,
          label: trackLabel(track.language, track.title, `Track ${track.track + 1}`),
          detail: channelLabel(track.channels),
        })),
        audio,
        (choice) => {
          audio = choice;
          start(media.currentTime);
        },
      );
    } else {
      player.setAudioTracks(null, 0, () => {});
    }
  };

  /** Loads the current quality from `from` seconds, falling back once. */
  const start = async (from: number) => {
    player.clearMessage();
    syncMenus();
    describe();
    try {
      const ticket = await server.ticket();
      if (closed) return;
      const source =
        quality === "original"
          ? { src: server.media(ticket, video.id), start: from, expectVideo: video.width > 0, crossOrigin: true }
          : { src: server.hls(ticket, video.id, quality, audio || undefined), hls: true, start: from, crossOrigin: true };
      await player.load(source);
    } catch (problem) {
      if (closed || (problem instanceof PlaybackError && problem.kind === "aborted")) return;
      if (quality === "original" && problem instanceof PlaybackError && problem.kind === "unsupported" && fallback) {
        quality = fallback;
        start(from);
        return;
      }
      showProblem(problem);
    }
  };

  const loadSubtitles = async () => {
    try {
      const ticket = await server.ticket();
      const items: Subtitle<string>[] = [];
      for (const file of video.subtitles) {
        const extension = file.file_name.split(".").pop()?.toLowerCase();
        if (extension !== "srt" && extension !== "vtt") continue;
        try {
          const response = await fetch(server.sidecarSubtitle(ticket, video.id, file.index));
          if (!response.ok) continue;
          const text = await response.text();
          const url = URL.createObjectURL(new Blob([extension === "srt" ? srtToVtt(text) : text], { type: "text/vtt" }));
          blobs.push(url);
          items.push({ id: `file-${file.index}`, label: trackLabel(file.language, null, file.file_name), language: file.language ?? undefined, src: url });
        } catch {
          // Leave out a file that cannot be read.
        }
      }
      for (const track of video.embedded_subtitles) {
        if (!track.text) continue;
        items.push({
          id: `embedded-${track.track}`,
          label: trackLabel(track.language, track.title, `Subtitles ${track.track + 1}`),
          language: track.language ?? undefined,
          src: server.embeddedSubtitle(ticket, video.id, track.track),
        });
      }
      if (!closed) player.setSubtitles(items, null);
    } catch {
      // Subtitles are optional.
    }
  };

  const onTime = () => {
    if (!media.paused && media.currentTime > 0) started = true;
    if (Date.now() - lastSaved > SAVE_EVERY_MS && !media.paused) save();
  };
  const onPause = () => save();
  const onEnded = () => save();
  const onHide = () => {
    if (document.visibilityState === "hidden") save(true);
  };
  const onPageHide = () => save(true);
  const onKey = (event: KeyboardEvent) => {
    // The player handles Escape first when it closes a menu.
    if (event.key === "Escape" && !event.defaultPrevented && !document.fullscreenElement) {
      context.onClose();
    }
  };
  media.addEventListener("timeupdate", onTime);
  media.addEventListener("pause", onPause);
  media.addEventListener("ended", onEnded);
  document.addEventListener("visibilitychange", onHide);
  window.addEventListener("pagehide", onPageHide);
  document.addEventListener("keydown", onKey);

  if (video.poster) {
    server.ticket().then((ticket) => !closed && player.setArtwork(server.poster(ticket, video.id)), () => {});
  }

  if (verdict === "no") {
    if (fallback) quality = fallback;
    else {
      player.showMessage(
        "This browser can't play this video, and the server can't convert it: FFmpeg isn't installed there.",
        [{ label: "Back to Library", onSelect: context.onClose }],
      );
    }
  }
  if (verdict !== "no" || fallback) {
    start(resumeAt);
    if (resumeAt > 0) {
      player.setStatus(`Resuming at ${formatTime(resumeAt)}`);
      setTimeout(() => !closed && describe(), 4000);
    }
  }
  loadSubtitles();
  root.focus({ preventScroll: true });

  return () => {
    if (closed) return;
    save(true);
    closed = true;
    media.removeEventListener("timeupdate", onTime);
    media.removeEventListener("pause", onPause);
    media.removeEventListener("ended", onEnded);
    document.removeEventListener("visibilitychange", onHide);
    window.removeEventListener("pagehide", onPageHide);
    document.removeEventListener("keydown", onKey);
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    player.destroy();
    root.remove();
    document.body.classList.remove("w-playing");
    for (const url of blobs) URL.revokeObjectURL(url);
  };
}
