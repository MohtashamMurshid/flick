// Types for flick-player.js, for pages written in TypeScript.

export interface Labels {
  play: string;
  pause: string;
  back: string;
  rewind: string;
  forward: string;
  mute: string;
  unmute: string;
  volume: string;
  speed: string;
  captions: string;
  captionsOff: string;
  settings: string;
  quality: string;
  audio: string;
  pip: string;
  airplay: string;
  fullscreen: string;
  exitFullscreen: string;
  seek: string;
  controls: string;
  loading: string;
}

export interface PlayerOptions {
  title?: string;
  /** Shows a back button that calls this. */
  onBack?: () => void;
  /** Resolves to hls.js's `Hls` class, for browsers without their own HLS. */
  loadHls?: () => Promise<unknown>;
  labels?: Partial<Labels>;
  /** An image URL for the lock screen. */
  artwork?: string;
  /** Called when playback fails after `load` resolved, such as a lost connection. */
  onFailure?: (error: PlaybackError) => void;
  /** Called after waiting for data for a while, to check whether the source is gone. */
  onStall?: () => void;
}

export interface Source {
  src: string;
  /** An HLS playlist rather than a file. */
  hls?: boolean;
  /** Seconds to start at. */
  start?: number;
  /** Start playing once the first frame shows; true unless false. */
  autoplay?: boolean;
  /** Fail when the browser plays the sound but shows no picture. */
  expectVideo?: boolean;
  /** Load with CORS, for subtitles from another origin. */
  crossOrigin?: boolean;
}

export interface Choice<Id> {
  id: Id;
  label: string;
  detail?: string;
}

export interface Subtitle<Id> {
  id: Id;
  label: string;
  language?: string;
  /** A WebVTT file. */
  src: string;
}

export interface MessageAction {
  label: string;
  onSelect: () => void;
  primary?: boolean;
}

export declare function formatTime(seconds: number): string;

export declare class PlaybackError extends Error {
  readonly kind: "unsupported" | "network" | "aborted";
  /** The HTTP status, when the server answered with an error. */
  readonly status?: number;
}

export declare class FlickPlayer {
  constructor(root: HTMLElement, options?: PlayerOptions);
  readonly root: HTMLElement;
  readonly video: HTMLVideoElement;
  setTitle(text: string): void;
  setStatus(text: string): void;
  setArtwork(url: string | undefined): void;
  showMessage(text: string, actions?: MessageAction[]): void;
  clearMessage(): void;
  setQualities<Id>(items: Choice<Id>[] | null, current: Id, onSelect: (id: Id) => void): void;
  setAudioTracks<Id>(items: Choice<Id>[] | null, current: Id, onSelect: (id: Id) => void): void;
  setSubtitles<Id>(items: Subtitle<Id>[] | null, current?: Id | null): void;
  showSubtitle<Id>(id: Id | null): void;
  load(source: Source): Promise<void>;
  detach(): void;
  play(): void;
  togglePlay(): void;
  seekBy(seconds: number): void;
  destroy(): void;
}
