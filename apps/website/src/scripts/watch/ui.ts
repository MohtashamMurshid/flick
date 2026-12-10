// Small DOM helpers and icons for the watch page. Built with the DOM API,
// never style attributes, so the page's Content-Security-Policy can forbid
// inline styles.

import type { Video } from "./server";

type Attributes = Record<string, string | number | boolean | undefined>;

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attributes: Attributes = {},
  ...children: (Node | string | null | undefined | false)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value === undefined || value === false) continue;
    if (name === "class") node.className = String(value);
    else node.setAttribute(name, value === true ? "" : String(value));
  }
  for (const child of children) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child);
  }
  return node;
}

const ICON_PATHS: Record<string, string> = {
  home: '<path d="M4.5 10.2 12 4.5l7.5 5.7v8.3c0 .8-.7 1.5-1.5 1.5h-3.5v-5.5h-5V20H6c-.8 0-1.5-.7-1.5-1.5z"/>',
  videos: '<rect x="3.5" y="4.5" width="17" height="15" rx="2.5"/><path d="M3.5 9h17M3.5 15h17M8 4.5v15M16 4.5v15"/>',
  shows: '<rect x="3.5" y="6.5" width="17" height="12" rx="2.5"/><path d="m8.5 3 3.5 3.5L15.5 3"/>',
  history: '<circle cx="12" cy="12" r="8"/><path d="M12 7.5V12l3 2"/>',
  search: '<circle cx="11" cy="11" r="6"/><path d="m15.5 15.5 4 4"/>',
  film: '<rect x="3.5" y="5.5" width="17" height="13" rx="2.5"/><path d="m10 9.2 5 2.8-5 2.8z"/>',
  back: '<path d="M14.5 5.5 8 12l6.5 6.5"/>',
  signOut: '<path d="M14 5H6.5C5.7 5 5 5.7 5 6.5v11c0 .8.7 1.5 1.5 1.5H14M10 12h10M16.5 8.5 20 12l-3.5 3.5"/>',
  refresh: '<path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3"/><path d="M19.5 4.5v4.2h-4.2"/>',
  check: '<path d="m5.5 12.5 4 4 9-9.5"/>',
};

export function icon(name: keyof typeof ICON_PATHS | string): SVGSVGElement {
  const template = document.createElement("template");
  template.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">${ICON_PATHS[name] ?? ""}</svg>`;
  return template.content.firstElementChild as SVGSVGElement;
}

/** `1:02:03`, `4:05`, or `0:07`. */
export function clock(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds || 0));
  const h = Math.floor(whole / 3600);
  const m = Math.floor((whole % 3600) / 60);
  const s = String(whole % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

const VIDEO_EXTENSION = /\.(mp4|m4v|mkv|webm|mov|avi|wmv|flv|ts|m2ts|mts|mpg|mpeg|ogv|3gp|vob|divx|rmvb|asf)$/i;

/** A title without the file's extension, and with dots read as spaces. */
export function displayTitle(video: Video): string {
  let title = video.title || video.file_name;
  if (VIDEO_EXTENSION.test(title)) {
    title = title.replace(VIDEO_EXTENSION, "");
    if (!title.includes(" ")) title = title.replace(/[._]+/g, " ");
  }
  return title.trim() || video.file_name;
}

/**
 * An episode's own name, without the show and the season and episode
 * numbers that a file name like `Show.S01E02.Name.mkv` carries; else
 * `Episode 2`.
 */
export function episodeTitle(video: Video): string {
  if (!video.episode) return displayTitle(video);
  const words = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
  let rest = displayTitle(video).replace(/\bs\d{1,2}\s*e\d{1,3}\b/i, " ").replace(/\b\d{1,2}x\d{1,3}\b/i, " ");
  const show = words(video.episode.show);
  if (words(rest).startsWith(show)) {
    let skipped = 0;
    // Drop as many leading characters as the show's name takes.
    const target = show.replace(/ /g, "");
    let index = 0;
    while (index < rest.length && skipped < target.length) {
      if (/[\p{L}\p{N}]/u.test(rest[index])) skipped++;
      index++;
    }
    rest = rest.slice(index);
  }
  // Release details after the name: 1080p, WEB-DL, x265, and so on.
  rest = rest.replace(/\b(2160p|1080p|720p|576p|480p|4k|uhd|web[ -]?dl|web[ -]?rip|blu[ -]?ray|brrip|bdrip|hdtv|dvdrip|x26[45]|h[ .]?26[45]|hevc|avc|aac|ac3|dts|ddp?5[ .]1|10bit|hdr|proper|repack)\b.*$/i, "");
  rest = rest.replace(/^[\s._\-–—:·]+|[\s._\-–—:·]+$/g, "").replace(/\s+/g, " ");
  return rest || `Episode ${video.episode.number}`;
}

/** `S1 E2`. */
export function episodeLabel(video: Video): string | null {
  return video.episode ? `S${video.episode.season} E${video.episode.number}` : null;
}

/** What a card says under its title: time left, not started, or watched. */
export function progressLine(video: Video): string {
  if (!video.complete) return `Downloading · ${Math.floor(video.progress * 100)}%`;
  const resume = video.resume;
  const duration = video.duration || resume?.duration || 0;
  if (resume?.finished) return duration ? `Watched · ${clock(duration)}` : "Watched";
  if (resume && resume.position > 0 && duration > 0) return `${clock(duration - resume.position)} left`;
  return duration ? `Not started · ${clock(duration)}` : "Not started";
}

/** How far through the video the saved position is, 0 to 1, or null. */
export function watchedFraction(video: Video): number | null {
  const resume = video.resume;
  const duration = video.duration || resume?.duration || 0;
  if (!resume || resume.finished || !duration || resume.position <= 0) return null;
  return Math.min(resume.position / duration, 1);
}

/** A stable hue for a title, for posterless cards. */
export function hue(text: string): number {
  let hash = 0;
  for (const char of text) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return hash % 360;
}

const languageNames = (() => {
  try {
    return new Intl.DisplayNames(undefined, { type: "language" });
  } catch {
    return null;
  }
})();

/** `English` from `eng` or `en`, or the code itself. */
export function languageName(code: string | null | undefined): string | null {
  if (!code) return null;
  try {
    return languageNames?.of(code) ?? code;
  } catch {
    return code;
  }
}
