// Flick's player for browsers: the controls of Flick's own player around a
// <video> element. One file with no dependencies, shared by the stream page
// Flick serves (crates/flick-cast embeds it) and flick.mohtasham.dev/watch
// (apps/website keeps a copy; run `npm run sync-player` there after a
// change). hls.js is passed in by the page that needs it.
//
// The page owns what to play and when to fall back; the player owns the
// controls, the keyboard, touch, full screen, picture in picture, AirPlay,
// the lock screen, and loading progressive files or HLS.

const SVG = (body, fill = false) =>
  `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false" class="${fill ? "fp-fill" : ""}">${body}</svg>`;

const ICONS = {
  play: SVG('<path d="M8 5.2v13.6a.8.8 0 0 0 1.2.7l10.6-6.8a.8.8 0 0 0 0-1.4L9.2 4.5A.8.8 0 0 0 8 5.2z"/>', true),
  pause: SVG('<rect x="6.5" y="4.5" width="3.8" height="15" rx="1.1"/><rect x="13.7" y="4.5" width="3.8" height="15" rx="1.1"/>', true),
  back: SVG('<path d="M14.5 5.5 8 12l6.5 6.5"/>'),
  rewind: SVG('<path d="M12 4.5a7.5 7.5 0 1 1-7.2 5.4"/><path d="M4.3 4.6v4.9h4.9"/><text x="12.2" y="15.4" text-anchor="middle">10</text>'),
  forward: SVG('<path d="M12 4.5a7.5 7.5 0 1 0 7.2 5.4"/><path d="M19.7 4.6v4.9h-4.9"/><text x="11.8" y="15.4" text-anchor="middle">10</text>'),
  volume: SVG('<path d="M4 9.3h3.1l4.4-3.6v12.6l-4.4-3.6H4z"/><path d="M15 9.3a3.9 3.9 0 0 1 0 5.4"/><path d="M17.6 6.8a7.4 7.4 0 0 1 0 10.4"/>'),
  muted: SVG('<path d="M4 9.3h3.1l4.4-3.6v12.6l-4.4-3.6H4z"/><path d="m15.5 9.5 5 5m0-5-5 5"/>'),
  captions: SVG('<rect x="3.5" y="5.5" width="17" height="13" rx="2.6"/><path d="M10.6 10.1a2.3 2.3 0 1 0 0 3.8M16.4 10.1a2.3 2.3 0 1 0 0 3.8"/>'),
  settings: SVG('<path d="M4 7.5h8.5M16.5 7.5H20M4 16.5h3.5M11.5 16.5H20"/><circle cx="14.5" cy="7.5" r="2"/><circle cx="9.5" cy="16.5" r="2"/>'),
  pip: SVG('<rect x="3" y="5" width="18" height="14" rx="2.5"/><rect x="12" y="11.5" width="6.5" height="5" rx="1" class="fp-solid"/>'),
  fullscreen: SVG('<path d="M4 9V5.6C4 4.7 4.7 4 5.6 4H9M15 4h3.4c.9 0 1.6.7 1.6 1.6V9M20 15v3.4c0 .9-.7 1.6-1.6 1.6H15M9 20H5.6C4.7 20 4 19.3 4 18.4V15"/>'),
  exitFullscreen: SVG('<path d="M9 4v3.4C9 8.3 8.3 9 7.4 9H4M20 9h-3.4C15.7 9 15 8.3 15 7.4V4M15 20v-3.4c0-.9.7-1.6 1.6-1.6H20M4 15h3.4c.9 0 1.6.7 1.6 1.6V20"/>'),
  airplay: SVG('<path d="M6.5 17H5.6C4.7 17 4 16.3 4 15.4V6.6C4 5.7 4.7 5 5.6 5h12.8c.9 0 1.6.7 1.6 1.6v8.8c0 .9-.7 1.6-1.6 1.6h-.9"/><path d="m12 14.5 4.5 5.5h-9z" class="fp-solid"/>'),
  check: SVG('<path d="m5.5 12.5 4 4 9-9.5"/>'),
};

const DEFAULT_LABELS = {
  play: "Play",
  pause: "Pause",
  back: "Back",
  rewind: "Back 10 seconds",
  forward: "Forward 10 seconds",
  mute: "Mute",
  unmute: "Unmute",
  volume: "Volume",
  speed: "Playback speed",
  captions: "Subtitles",
  captionsOff: "Off",
  settings: "Quality and audio",
  quality: "Quality",
  audio: "Audio",
  pip: "Picture in picture",
  airplay: "AirPlay",
  fullscreen: "Full screen",
  exitFullscreen: "Exit full screen",
  seek: "Seek",
  controls: "Player controls",
  loading: "Loading…",
};

const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2];
const HIDE_AFTER_MS = 2500;
const SPINNER_DELAY_MS = 350;
/** Waiting this long for data asks the page whether the source is gone. */
const STALL_MS = 10_000;
const VOLUME_KEY = "flick-player-volume";

/** `1:02:03`, `4:05`, or `0:07`. */
export function formatTime(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) seconds = 0;
  const whole = Math.floor(seconds);
  const h = Math.floor(whole / 3600);
  const m = Math.floor((whole % 3600) / 60);
  const s = String(whole % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

function element(tag, className, attributes = {}) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  return node;
}

function iconButton(className, icon, label) {
  const button = element("button", `fp-button ${className}`, { type: "button", "aria-label": label, title: label });
  button.innerHTML = ICONS[icon];
  return button;
}

function readVolume() {
  try {
    const saved = JSON.parse(localStorage.getItem(VOLUME_KEY) || "null");
    if (saved && typeof saved.volume === "number") return saved;
  } catch {
    // Storage can be unavailable; the defaults apply.
  }
  return null;
}

function saveVolume(volume, muted) {
  try {
    localStorage.setItem(VOLUME_KEY, JSON.stringify({ volume, muted }));
  } catch {
    // Not remembered, which is fine.
  }
}

const isApple = () => navigator.vendor === "Apple Computer, Inc.";

/**
 * Why a source could not play: `unsupported` when the browser cannot decode
 * it, `network` when it could not be fetched, `aborted` when another load
 * replaced it.
 */
export class PlaybackError extends Error {
  constructor(kind, message, status) {
    super(message);
    this.kind = kind;
    this.status = status;
  }
}

export class FlickPlayer {
  /**
   * @param {HTMLElement} root An empty element; the player fills it.
   * @param {object} [options]
   * @param {string} [options.title]
   * @param {() => void} [options.onBack] Shows a back button that calls this.
   * @param {() => Promise<any>} [options.loadHls] Resolves to hls.js's `Hls` class.
   * @param {Partial<typeof DEFAULT_LABELS>} [options.labels]
   * @param {string} [options.artwork] An image URL for the lock screen.
   * @param {(error: PlaybackError) => void} [options.onFailure] Called when
   *   playback fails after {@link load} resolved, such as a lost connection.
   * @param {() => void} [options.onStall] Called when playback has waited for
   *   data for a while, so the page can check whether its source is gone;
   *   browsers can take much longer to give up on their own.
   */
  constructor(root, options = {}) {
    this.root = root;
    this.options = options;
    this.labels = { ...DEFAULT_LABELS, ...(options.labels || {}) };
    this.hls = null;
    this.attempt = 0;
    /** The attempt whose load resolved; its later failures are reported. */
    this.playing = 0;
    this.menuFor = null;
    this.hideTimer = 0;
    this.spinnerTimer = 0;
    this.lastTap = { time: 0, x: 0 };
    this.qualities = null;
    this.audioTracks = null;
    this.subtitles = [];
    this.cleanups = [];
    this.build();
    this.setTitle(options.title || "");
    this.restoreVolume();
    this.bind();
    this.sync();
  }

  // ── Building ─────────────────────────────────────────────────────────

  build() {
    const L = this.labels;
    const root = this.root;
    root.classList.add("fp");
    root.dataset.state = "paused";
    root.dataset.started = "false";
    root.dataset.controls = "shown";
    root.tabIndex = -1;

    this.video = element("video", "fp-video", { playsinline: "", "webkit-playsinline": "", preload: "auto" });
    this.video.disableRemotePlayback = false;

    const shadeTop = element("div", "fp-shade fp-shade-top");
    const shadeBottom = element("div", "fp-shade fp-shade-bottom");
    this.spinner = element("div", "fp-spinner", { hidden: "", "aria-hidden": "true" });
    this.bigPlay = iconButton("fp-big-play", "play", L.play);

    this.message = element("div", "fp-message", { hidden: "", role: "alert" });
    this.messageText = element("p", "fp-message-text");
    this.messageActions = element("div", "fp-message-actions");
    this.message.append(this.messageText, this.messageActions);

    const top = element("header", "fp-top");
    if (this.options.onBack) {
      this.backButton = iconButton("fp-back", "back", L.back);
      top.append(this.backButton);
    }
    const heading = element("div", "fp-heading");
    this.title = element("h1", "fp-title");
    this.status = element("p", "fp-status", { role: "status", "aria-live": "polite" });
    heading.append(this.title, this.status);
    top.append(heading);

    const bar = element("div", "fp-bar", { role: "group", "aria-label": L.controls });
    const row = element("div", "fp-row");
    const left = element("div", "fp-side fp-left");
    this.muteButton = iconButton("fp-mute", "volume", L.mute);
    this.volume = element("input", "fp-volume", {
      type: "range", min: "0", max: "1", step: "0.02", "aria-label": L.volume,
    });
    left.append(this.muteButton, this.volume);

    const center = element("div", "fp-center");
    this.rewindButton = iconButton("fp-rewind", "rewind", L.rewind);
    this.playButton = iconButton("fp-play", "play", L.play);
    this.forwardButton = iconButton("fp-forward", "forward", L.forward);
    center.append(this.rewindButton, this.playButton, this.forwardButton);

    const right = element("div", "fp-side fp-right");
    this.speedButton = element("button", "fp-button fp-speed", {
      type: "button", "aria-label": L.speed, title: L.speed, "aria-haspopup": "menu",
    });
    this.captionsButton = iconButton("fp-captions", "captions", L.captions);
    this.captionsButton.setAttribute("aria-haspopup", "menu");
    this.settingsButton = iconButton("fp-settings", "settings", L.settings);
    this.settingsButton.setAttribute("aria-haspopup", "menu");
    this.airplayButton = iconButton("fp-airplay", "airplay", L.airplay);
    this.pipButton = iconButton("fp-pip", "pip", L.pip);
    this.fullscreenButton = iconButton("fp-fullscreen", "fullscreen", L.fullscreen);
    right.append(
      this.speedButton, this.captionsButton, this.settingsButton,
      this.airplayButton, this.pipButton, this.fullscreenButton,
    );
    row.append(left, center, right);

    const timeline = element("div", "fp-row fp-timeline");
    this.elapsed = element("span", "fp-time fp-elapsed");
    this.remaining = element("span", "fp-time fp-remaining");
    this.scrub = element("div", "fp-scrub", {
      role: "slider", tabindex: "0", "aria-label": L.seek, "aria-valuemin": "0",
    });
    const track = element("div", "fp-scrub-track");
    this.buffered = element("div", "fp-scrub-buffered");
    this.played = element("div", "fp-scrub-played");
    track.append(this.buffered, this.played);
    this.thumb = element("div", "fp-scrub-thumb");
    this.tip = element("div", "fp-scrub-tip", { hidden: "" });
    this.scrub.append(track, this.thumb, this.tip);
    timeline.append(this.elapsed, this.scrub, this.remaining);
    bar.append(row, timeline);
    this.bar = bar;

    this.menu = element("div", "fp-menu", { hidden: "", role: "menu" });

    root.replaceChildren(
      this.video, shadeTop, shadeBottom, this.spinner, this.bigPlay,
      this.message, top, bar, this.menu,
    );

    this.captionsButton.hidden = true;
    this.settingsButton.hidden = true;
    this.airplayButton.hidden = true;
    this.pipButton.hidden = !this.pipSupported();
    this.fullscreenButton.hidden = !this.fullscreenSupported();
  }

  // ── Public API ───────────────────────────────────────────────────────

  setTitle(text) {
    this.title.textContent = text;
    this.title.title = text;
    this.updateSession();
  }

  setStatus(text) {
    this.status.textContent = text || "";
  }

  setArtwork(url) {
    this.options.artwork = url;
    this.updateSession();
  }

  /** Shows a message over the video, with buttons. */
  showMessage(text, actions = []) {
    this.messageText.textContent = text;
    this.messageActions.replaceChildren(
      ...actions.map(({ label, onSelect, primary }) => {
        const button = element("button", `fp-action${primary ? " fp-action-primary" : ""}`, { type: "button" });
        button.textContent = label;
        button.addEventListener("click", onSelect);
        return button;
      }),
    );
    this.message.hidden = false;
    this.root.dataset.message = "true";
    this.setSpinner(false);
    this.showControls();
  }

  clearMessage() {
    this.message.hidden = true;
    delete this.root.dataset.message;
  }

  /**
   * Quality choices for the settings menu, such as Original and 1080p.
   * `items` is `[{id, label, detail?}]`; null hides them.
   */
  setQualities(items, current, onSelect) {
    this.qualities = items && items.length > 1 ? { items, current, onSelect } : null;
    this.syncSettings();
  }

  /** Audio track choices for the settings menu, as for qualities. */
  setAudioTracks(items, current, onSelect) {
    this.audioTracks = items && items.length > 1 ? { items, current, onSelect } : null;
    this.syncSettings();
  }

  /**
   * Subtitle tracks: `[{id, label, language?, src}]` of WebVTT files. The
   * one whose id is `current` shows; null shows none.
   */
  setSubtitles(items, current = null) {
    for (const track of this.video.querySelectorAll("track")) track.remove();
    this.subtitles = (items || []).map((item) => {
      const track = element("track", "", { kind: "subtitles", label: item.label, src: item.src });
      if (item.language) track.setAttribute("srclang", item.language);
      this.video.append(track);
      return { ...item, track };
    });
    this.captionsButton.hidden = this.subtitles.length === 0;
    this.showSubtitle(current);
  }

  showSubtitle(id) {
    this.currentSubtitle = id;
    for (const { id: each, track } of this.subtitles) {
      track.track.mode = each === id ? "showing" : "disabled";
    }
    this.captionsButton.classList.toggle("fp-on", id !== null && id !== undefined);
  }

  /**
   * Plays `src`, a file or (with `hls`) an HLS playlist. HLS goes to
   * Safari's own player, or to hls.js elsewhere. Resolves once the first
   * frame can show; rejects with a {@link PlaybackError}.
   *
   * @param {{src: string, hls?: boolean, start?: number, autoplay?: boolean,
   *   expectVideo?: boolean, crossOrigin?: boolean}} source
   */
  load(source) {
    const attempt = ++this.attempt;
    this.detach();
    this.clearMessage();
    this.setSpinner(true);
    const video = this.video;
    if (source.crossOrigin) video.crossOrigin = "anonymous";
    else video.removeAttribute("crossorigin");
    const start = source.start || 0;
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (error) => {
        if (settled) return;
        settled = true;
        video.removeEventListener("loadeddata", ready);
        video.removeEventListener("error", failed);
        if (attempt !== this.attempt) {
          reject(new PlaybackError("aborted", "Another video was loaded"));
        } else if (error) {
          this.setSpinner(false);
          reject(error);
        } else {
          this.playing = attempt;
          resolve();
        }
      };
      const ready = () => {
        if (source.expectVideo && video.videoWidth === 0) {
          done(new PlaybackError("unsupported", "The browser plays the sound but not the picture"));
          return;
        }
        done();
        if (source.autoplay !== false) this.play();
      };
      const failed = () => {
        const code = video.error ? video.error.code : 0;
        // 2 is MEDIA_ERR_NETWORK; 3 and 4 mean the browser cannot decode it.
        done(new PlaybackError(code === 2 ? "network" : "unsupported", video.error?.message || "The video could not play"));
      };
      video.addEventListener("loadeddata", ready);
      video.addEventListener("error", failed);

      if (!source.hls) {
        video.src = source.src;
        if (start > 0) {
          video.addEventListener("loadedmetadata", () => {
            if (attempt === this.attempt) video.currentTime = start;
          }, { once: true });
        }
        video.load();
        return;
      }
      const native = () => {
        if (!video.canPlayType("application/vnd.apple.mpegurl")) {
          done(new PlaybackError("unsupported", "This browser cannot play HLS"));
          return;
        }
        video.src = source.src;
        video.addEventListener("loadedmetadata", () => {
          if (attempt !== this.attempt) return;
          if (start > 0) video.currentTime = start;
          else if (video.seekable.length && video.currentTime > video.seekable.start(0) + 1) {
            // A growing playlist can start near its live edge.
            video.currentTime = video.seekable.start(0);
          }
        }, { once: true });
        video.load();
      };
      if (isApple() || !this.options.loadHls) {
        native();
        return;
      }
      this.options.loadHls().then((Hls) => {
        if (attempt !== this.attempt) return done();
        if (!Hls || !Hls.isSupported()) return native();
        const hls = new Hls({ startPosition: start, backBufferLength: 90, enableWorker: false });
        this.hls = hls;
        let recovered = false;
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (!data.fatal || attempt !== this.attempt) return;
          if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !recovered) {
            recovered = true;
            hls.recoverMediaError();
            return;
          }
          const status = data.response && data.response.code;
          const error = new PlaybackError(
            data.type === Hls.ErrorTypes.NETWORK_ERROR ? "network" : "unsupported",
            data.details || "The stream could not play",
            status,
          );
          if (settled) this.fail(attempt, error);
          else done(error);
        });
        hls.loadSource(source.src);
        hls.attachMedia(video);
      }, () => native());
    });
  }

  /** Calls `onStall` if the playing attempt still waits after a while. */
  watchStall() {
    clearTimeout(this.stallTimer);
    const attempt = this.attempt;
    if (this.playing !== attempt || !this.options.onStall) return;
    this.stallTimer = setTimeout(() => {
      if (attempt === this.attempt && this.playing === attempt && this.video.readyState < 3) this.options.onStall();
    }, STALL_MS);
  }

  /** Reports a failure of the attempt that is playing, once. */
  fail(attempt, error) {
    if (attempt !== this.attempt || this.playing !== attempt) return;
    this.playing = 0;
    this.setSpinner(false);
    this.options.onFailure?.(error);
  }

  /** Stops loading and leaves an empty player. */
  detach() {
    if (this.hls) {
      this.hls.destroy();
      this.hls = null;
    }
    if (this.video.getAttribute("src")) {
      this.video.removeAttribute("src");
      this.video.load();
    }
  }

  play() {
    const playing = this.video.play();
    if (playing && playing.catch) {
      playing.catch((problem) => {
        // Autoplay with sound refused: show the first frame and the play button.
        if (problem && problem.name === "NotAllowedError") {
          this.setSpinner(false);
          this.sync();
          this.showControls();
        }
      });
    }
  }

  togglePlay() {
    if (this.video.paused || this.video.ended) this.play();
    else this.video.pause();
  }

  seekBy(seconds) {
    const { start, end } = this.range();
    this.video.currentTime = Math.min(Math.max(this.video.currentTime + seconds, start), end || Infinity);
    this.showControls();
  }

  destroy() {
    this.attempt++;
    this.detach();
    clearTimeout(this.hideTimer);
    clearTimeout(this.spinnerTimer);
    clearTimeout(this.stallTimer);
    for (const cleanup of this.cleanups) cleanup();
    this.cleanups = [];
    if ("mediaSession" in navigator) {
      try {
        navigator.mediaSession.metadata = null;
      } catch {
        // Nothing to clear.
      }
    }
    this.root.replaceChildren();
  }

  // ── Events ───────────────────────────────────────────────────────────

  listen(target, type, handler, options) {
    target.addEventListener(type, handler, options);
    this.cleanups.push(() => target.removeEventListener(type, handler, options));
  }

  bind() {
    const video = this.video;
    const sync = () => this.sync();
    for (const type of ["play", "pause", "ended", "durationchange", "loadedmetadata", "ratechange", "volumechange", "emptied"]) {
      this.listen(video, type, sync);
    }
    this.listen(video, "timeupdate", () => this.syncTime());
    this.listen(video, "error", () => {
      const code = video.error ? video.error.code : 0;
      this.fail(this.attempt, new PlaybackError(code === 2 ? "network" : "unsupported", video.error?.message || "Playback stopped"));
    });
    this.listen(video, "progress", () => this.syncTime());
    this.listen(video, "waiting", () => {
      this.setSpinner(true);
      this.watchStall();
    });
    this.listen(video, "seeking", () => this.setSpinner(true));
    for (const type of ["playing", "canplay", "seeked", "pause"]) {
      this.listen(video, type, () => {
        this.setSpinner(false);
        clearTimeout(this.stallTimer);
      });
    }
    this.listen(video, "playing", () => {
      this.root.dataset.started = "true";
      this.scheduleHide();
    });
    this.listen(video, "pause", () => this.showControls());

    this.listen(this.playButton, "click", () => this.togglePlay());
    this.listen(this.bigPlay, "click", () => this.play());
    this.listen(this.rewindButton, "click", () => this.seekBy(-10));
    this.listen(this.forwardButton, "click", () => this.seekBy(10));
    this.listen(this.muteButton, "click", () => {
      if (video.muted || video.volume === 0) {
        video.muted = false;
        if (video.volume === 0) video.volume = 0.5;
      } else {
        video.muted = true;
      }
    });
    this.listen(this.volume, "input", () => {
      video.volume = Number(this.volume.value);
      video.muted = video.volume === 0;
    });
    this.listen(this.speedButton, "click", () => this.toggleMenu(this.speedButton, () => this.speedMenu()));
    this.listen(this.captionsButton, "click", () => this.toggleMenu(this.captionsButton, () => this.captionsMenu()));
    this.listen(this.settingsButton, "click", () => this.toggleMenu(this.settingsButton, () => this.settingsMenu()));
    this.listen(this.pipButton, "click", () => this.togglePip());
    this.listen(this.fullscreenButton, "click", () => this.toggleFullscreen());
    this.listen(this.airplayButton, "click", () => video.webkitShowPlaybackTargetPicker?.());
    if (this.backButton) this.listen(this.backButton, "click", () => this.options.onBack());
    if (window.WebKitPlaybackTargetAvailabilityEvent) {
      this.listen(video, "webkitplaybacktargetavailabilitychanged", (event) => {
        this.airplayButton.hidden = event.availability !== "available";
      });
    }
    this.listen(document, "fullscreenchange", sync);
    this.listen(document, "webkitfullscreenchange", sync);

    this.bindScrub();
    this.bindPointer();
    this.bindKeys();
    this.bindSession();
  }

  bindPointer() {
    const root = this.root;
    this.listen(root, "pointermove", (event) => {
      if (event.pointerType === "mouse") this.showControls();
    });
    this.listen(root, "pointerleave", (event) => {
      if (event.pointerType === "mouse" && !this.video.paused && this.menu.hidden) this.hideControls();
    });
    this.listen(root, "focusin", () => this.showControls());
    // A click on the picture: play or pause with a mouse; with touch, show
    // or hide the controls, and a double tap on either side skips 10 s.
    this.listen(this.video, "click", (event) => {
      if (!this.menu.hidden) {
        this.closeMenu();
        return;
      }
      if (event.pointerType === "touch" || this.root.dataset.touch === "true") {
        const now = Date.now();
        const third = this.root.clientWidth / 3;
        const side = event.offsetX < third ? -1 : event.offsetX > third * 2 ? 1 : 0;
        if (now - this.lastTap.time < 300 && side !== 0 && Math.abs(event.offsetX - this.lastTap.x) < 80) {
          this.seekBy(side * 10);
          this.flashSkip(side);
          this.lastTap.time = 0;
          return;
        }
        this.lastTap = { time: now, x: event.offsetX };
        if (this.root.dataset.controls === "shown" && !this.video.paused) this.hideControls();
        else this.showControls();
        return;
      }
      this.togglePlay();
    });
    this.listen(root, "pointerdown", (event) => {
      root.dataset.touch = String(event.pointerType === "touch");
    });
    this.listen(this.video, "dblclick", (event) => {
      if (this.root.dataset.touch !== "true") {
        event.preventDefault();
        this.toggleFullscreen();
      }
    });
    this.listen(document, "pointerdown", (event) => {
      if (!this.menu.hidden && !this.menu.contains(event.target) && event.target !== this.menuFor && !this.menuFor?.contains(event.target)) {
        this.closeMenu();
      }
    });
  }

  bindKeys() {
    this.listen(document, "keydown", (event) => {
      if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target;
      if (target instanceof HTMLElement && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName))) {
        if (!(target === this.volume && /^(k| |m|f)$/i.test(event.key))) return;
      }
      // Only while the player is on screen.
      if (!this.root.isConnected || this.root.getClientRects().length === 0) return;
      const video = this.video;
      let handled = true;
      switch (event.key) {
        case " ":
        case "k":
        case "K":
          if (target instanceof HTMLButtonElement && event.key === " ") return;
          this.togglePlay();
          break;
        case "ArrowLeft":
          if (target === this.scrub) return;
          this.seekBy(-5);
          break;
        case "ArrowRight":
          if (target === this.scrub) return;
          this.seekBy(5);
          break;
        case "j":
        case "J":
          this.seekBy(-10);
          break;
        case "l":
        case "L":
          this.seekBy(10);
          break;
        case "ArrowUp":
          video.volume = Math.min(1, video.volume + 0.05);
          video.muted = false;
          break;
        case "ArrowDown":
          video.volume = Math.max(0, video.volume - 0.05);
          break;
        case "m":
        case "M":
          video.muted = !video.muted;
          break;
        case "f":
        case "F":
          this.toggleFullscreen();
          break;
        case "c":
        case "C":
          if (this.subtitles.length) {
            const showing = this.currentSubtitle !== null && this.currentSubtitle !== undefined;
            this.showSubtitle(showing ? null : this.subtitles[0].id);
          } else handled = false;
          break;
        case "<":
          this.stepSpeed(-1);
          break;
        case ">":
          this.stepSpeed(1);
          break;
        case "Escape":
          if (!this.menu.hidden) this.closeMenu();
          else handled = false;
          break;
        default:
          if (/^[0-9]$/.test(event.key)) {
            const { start, end } = this.range();
            if (end > start) video.currentTime = start + ((end - start) * Number(event.key)) / 10;
          } else handled = false;
      }
      if (handled) {
        event.preventDefault();
        this.showControls();
      }
    });
  }

  bindScrub() {
    const scrub = this.scrub;
    const fraction = (event) => {
      const box = scrub.getBoundingClientRect();
      return Math.min(Math.max((event.clientX - box.left) / box.width, 0), 1);
    };
    const timeAt = (f) => {
      const { start, end } = this.range();
      return start + (end - start) * f;
    };
    let dragging = false;
    let resume = false;
    const move = (event) => {
      const f = fraction(event);
      this.showTip(f, timeAt(f));
      if (dragging) {
        this.setPlayed(f);
        this.video.currentTime = timeAt(f);
      }
    };
    this.listen(scrub, "pointerdown", (event) => {
      if (event.button !== 0) return;
      dragging = true;
      resume = !this.video.paused;
      if (resume) this.video.pause();
      scrub.setPointerCapture(event.pointerId);
      scrub.dataset.dragging = "true";
      move(event);
    });
    this.listen(scrub, "pointermove", move);
    const end = (event) => {
      if (!dragging) return;
      dragging = false;
      delete scrub.dataset.dragging;
      this.video.currentTime = timeAt(fraction(event));
      if (resume) this.play();
      if (event.pointerType !== "mouse") this.tip.hidden = true;
    };
    this.listen(scrub, "pointerup", end);
    this.listen(scrub, "pointercancel", end);
    this.listen(scrub, "pointerleave", () => {
      if (!dragging) this.tip.hidden = true;
    });
    this.listen(scrub, "keydown", (event) => {
      const step = { ArrowLeft: -5, ArrowRight: 5, PageDown: -60, PageUp: 60 }[event.key];
      if (step) {
        event.preventDefault();
        this.seekBy(step);
      } else if (event.key === "Home" || event.key === "End") {
        event.preventDefault();
        const { start, end } = this.range();
        this.video.currentTime = event.key === "Home" ? start : end;
      }
    });
  }

  bindSession() {
    if (!("mediaSession" in navigator)) return;
    const session = navigator.mediaSession;
    const handlers = {
      play: () => this.play(),
      pause: () => this.video.pause(),
      seekbackward: (details) => this.seekBy(-(details.seekOffset || 10)),
      seekforward: (details) => this.seekBy(details.seekOffset || 10),
      seekto: (details) => {
        if (typeof details.seekTime === "number") this.video.currentTime = details.seekTime;
      },
    };
    for (const [action, handler] of Object.entries(handlers)) {
      try {
        session.setActionHandler(action, handler);
        this.cleanups.push(() => {
          try {
            session.setActionHandler(action, null);
          } catch {
            // Already gone.
          }
        });
      } catch {
        // This browser does not support the action.
      }
    }
  }

  updateSession() {
    if (!("mediaSession" in navigator) || typeof MediaMetadata === "undefined") return;
    try {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: this.title.textContent,
        artist: "Flick",
        artwork: this.options.artwork ? [{ src: this.options.artwork }] : [],
      });
    } catch {
      // Lock screen details are optional.
    }
  }

  // ── State ────────────────────────────────────────────────────────────

  /** The seekable span: the file, or a growing playlist's window. */
  range() {
    const video = this.video;
    if (Number.isFinite(video.duration) && video.duration > 0) return { start: 0, end: video.duration };
    if (video.seekable.length) {
      return { start: video.seekable.start(0), end: video.seekable.end(video.seekable.length - 1) };
    }
    return { start: 0, end: 0 };
  }

  sync() {
    const video = this.video;
    const L = this.labels;
    const paused = video.paused || video.ended;
    this.root.dataset.state = paused ? "paused" : "playing";
    this.playButton.innerHTML = paused ? ICONS.play : ICONS.pause;
    this.playButton.setAttribute("aria-label", paused ? L.play : L.pause);
    this.playButton.title = paused ? L.play : L.pause;
    const silent = video.muted || video.volume === 0;
    this.muteButton.innerHTML = silent ? ICONS.muted : ICONS.volume;
    this.muteButton.setAttribute("aria-label", silent ? L.unmute : L.mute);
    this.muteButton.title = silent ? L.unmute : L.mute;
    this.volume.value = String(video.muted ? 0 : video.volume);
    this.volume.style.setProperty("--level", String(video.muted ? 0 : video.volume));
    saveVolume(video.volume, video.muted);
    this.speedButton.textContent = `${video.playbackRate}×`;
    const full = Boolean(document.fullscreenElement || document.webkitFullscreenElement);
    this.fullscreenButton.innerHTML = full ? ICONS.exitFullscreen : ICONS.fullscreen;
    const fullLabel = full ? L.exitFullscreen : L.fullscreen;
    this.fullscreenButton.setAttribute("aria-label", fullLabel);
    this.fullscreenButton.title = fullLabel;
    if ("mediaSession" in navigator) {
      try {
        navigator.mediaSession.playbackState = paused ? "paused" : "playing";
      } catch {
        // Optional.
      }
    }
    this.syncTime();
  }

  syncTime() {
    const video = this.video;
    const { start, end } = this.range();
    const span = end - start;
    const now = Math.max(video.currentTime - start, 0);
    const f = span > 0 ? Math.min(now / span, 1) : 0;
    if (this.scrub.dataset.dragging !== "true") this.setPlayed(f);
    let buffered = 0;
    for (let i = 0; i < video.buffered.length; i++) {
      if (video.buffered.start(i) <= video.currentTime + 0.5) buffered = Math.max(buffered, video.buffered.end(i));
    }
    this.buffered.style.setProperty("--fraction", String(span > 0 ? Math.min(Math.max(buffered - start, 0) / span, 1) : 0));
    this.elapsed.textContent = formatTime(now);
    this.remaining.textContent = span > 0 ? `-${formatTime(span - now)}` : formatTime(0);
    this.scrub.setAttribute("aria-valuemax", String(Math.round(span)));
    this.scrub.setAttribute("aria-valuenow", String(Math.round(now)));
    this.scrub.setAttribute("aria-valuetext", `${formatTime(now)} / ${formatTime(span)}`);
    if ("mediaSession" in navigator && navigator.mediaSession.setPositionState && Number.isFinite(video.duration) && video.duration > 0) {
      try {
        navigator.mediaSession.setPositionState({
          duration: video.duration,
          position: Math.min(video.currentTime, video.duration),
          playbackRate: video.playbackRate || 1,
        });
      } catch {
        // Optional.
      }
    }
  }

  setPlayed(f) {
    this.played.style.setProperty("--fraction", String(f));
    this.thumb.style.setProperty("--fraction", String(f));
  }

  showTip(f, seconds) {
    this.tip.hidden = false;
    this.tip.textContent = formatTime(seconds - this.range().start);
    this.tip.style.setProperty("--fraction", String(f));
  }

  setSpinner(on) {
    clearTimeout(this.spinnerTimer);
    if (on) {
      this.spinnerTimer = setTimeout(() => {
        this.spinner.hidden = false;
      }, SPINNER_DELAY_MS);
    } else {
      this.spinner.hidden = true;
    }
  }

  restoreVolume() {
    const saved = readVolume();
    if (saved) {
      this.video.volume = Math.min(Math.max(saved.volume, 0), 1);
      this.video.muted = Boolean(saved.muted);
    }
  }

  showControls() {
    this.root.dataset.controls = "shown";
    this.scheduleHide();
  }

  hideControls() {
    if (this.video.paused || !this.menu.hidden || this.root.dataset.message) return;
    if (this.bar.contains(document.activeElement) && this.root.dataset.touch !== "true" && document.activeElement !== this.playButton) {
      // A keyboard user is in the controls.
      if (document.activeElement?.matches(":focus-visible")) return;
    }
    this.root.dataset.controls = "hidden";
    this.tip.hidden = true;
  }

  scheduleHide() {
    clearTimeout(this.hideTimer);
    this.hideTimer = setTimeout(() => this.hideControls(), HIDE_AFTER_MS);
  }

  flashSkip(side) {
    const flash = element("div", `fp-skip ${side < 0 ? "fp-skip-back" : "fp-skip-ahead"}`, { "aria-hidden": "true" });
    flash.innerHTML = side < 0 ? ICONS.rewind : ICONS.forward;
    this.root.append(flash);
    setTimeout(() => flash.remove(), 650);
  }

  stepSpeed(direction) {
    const index = SPEEDS.indexOf(this.video.playbackRate);
    const next = SPEEDS[Math.min(Math.max((index === -1 ? 2 : index) + direction, 0), SPEEDS.length - 1)];
    this.video.playbackRate = next;
  }

  syncSettings() {
    this.settingsButton.hidden = !this.qualities && !this.audioTracks;
  }

  // ── Picture in picture and full screen ─────────────────────────────

  pipSupported() {
    const video = this.video;
    return Boolean(
      (document.pictureInPictureEnabled && video.requestPictureInPicture && !video.disablePictureInPicture) ||
      (video.webkitSupportsPresentationMode && video.webkitSupportsPresentationMode("picture-in-picture")),
    );
  }

  togglePip() {
    const video = this.video;
    if (document.pictureInPictureElement) {
      document.exitPictureInPicture().catch(() => {});
    } else if (video.requestPictureInPicture && document.pictureInPictureEnabled) {
      video.requestPictureInPicture().catch(() => {});
    } else if (video.webkitSetPresentationMode) {
      video.webkitSetPresentationMode(video.webkitPresentationMode === "picture-in-picture" ? "inline" : "picture-in-picture");
    }
  }

  fullscreenSupported() {
    return Boolean(
      document.fullscreenEnabled || document.webkitFullscreenEnabled || this.video.webkitEnterFullscreen,
    );
  }

  toggleFullscreen() {
    const root = this.root;
    if (document.fullscreenElement || document.webkitFullscreenElement) {
      (document.exitFullscreen || document.webkitExitFullscreen).call(document)?.catch?.(() => {});
    } else if (root.requestFullscreen && document.fullscreenEnabled) {
      root.requestFullscreen().catch(() => {});
    } else if (root.webkitRequestFullscreen && document.webkitFullscreenEnabled) {
      root.webkitRequestFullscreen();
    } else if (this.video.webkitEnterFullscreen) {
      // iPhone: only the system player goes full screen.
      this.video.webkitEnterFullscreen();
    }
  }

  // ── Menus ────────────────────────────────────────────────────────────

  toggleMenu(button, build) {
    if (!this.menu.hidden && this.menuFor === button) {
      this.closeMenu();
      return;
    }
    this.menuFor = button;
    this.menu.replaceChildren(...build());
    this.menu.hidden = false;
    button.setAttribute("aria-expanded", "true");
    const box = button.getBoundingClientRect();
    const host = this.root.getBoundingClientRect();
    const width = this.menu.offsetWidth;
    const left = Math.min(Math.max(box.left + box.width / 2 - width / 2 - host.left, 8), host.width - width - 8);
    this.menu.style.setProperty("--left", `${left}px`);
    this.menu.style.setProperty("--bottom", `${host.bottom - box.top + 10}px`);
    this.showControls();
    this.menu.querySelector("[aria-checked=true]")?.focus({ preventScroll: true }) ||
      this.menu.querySelector("button")?.focus({ preventScroll: true });
  }

  closeMenu() {
    if (this.menu.hidden) return;
    this.menu.hidden = true;
    this.menuFor?.setAttribute("aria-expanded", "false");
    this.menuFor = null;
    this.scheduleHide();
  }

  menuSection(title, items, current, onSelect) {
    const nodes = [];
    if (title) {
      const heading = element("p", "fp-menu-title");
      heading.textContent = title;
      nodes.push(heading);
    }
    for (const item of items) {
      const checked = item.id === current;
      const option = element("button", "fp-menu-item", {
        type: "button", role: "menuitemradio", "aria-checked": String(checked),
      });
      const mark = element("span", "fp-menu-check");
      mark.innerHTML = checked ? ICONS.check : "";
      const label = element("span", "fp-menu-label");
      label.textContent = item.label;
      option.append(mark, label);
      if (item.detail) {
        const detail = element("span", "fp-menu-detail");
        detail.textContent = item.detail;
        option.append(detail);
      }
      option.addEventListener("click", () => {
        this.closeMenu();
        if (!checked) onSelect(item.id);
      });
      nodes.push(option);
    }
    return nodes;
  }

  speedMenu() {
    return this.menuSection(
      this.labels.speed,
      SPEEDS.map((speed) => ({ id: speed, label: speed === 1 ? "Normal" : `${speed}×` })),
      this.video.playbackRate,
      (speed) => {
        this.video.playbackRate = speed;
      },
    );
  }

  captionsMenu() {
    const items = [{ id: null, label: this.labels.captionsOff }, ...this.subtitles.map(({ id, label }) => ({ id, label }))];
    return this.menuSection(this.labels.captions, items, this.currentSubtitle ?? null, (id) => this.showSubtitle(id));
  }

  settingsMenu() {
    const nodes = [];
    if (this.qualities) {
      const { items, current, onSelect } = this.qualities;
      nodes.push(...this.menuSection(this.labels.quality, items, current, (id) => {
        this.qualities.current = id;
        onSelect(id);
      }));
    }
    if (this.audioTracks) {
      if (nodes.length) nodes.push(element("hr", "fp-menu-rule"));
      const { items, current, onSelect } = this.audioTracks;
      nodes.push(...this.menuSection(this.labels.audio, items, current, (id) => {
        this.audioTracks.current = id;
        onSelect(id);
      }));
    }
    return nodes;
  }
}
