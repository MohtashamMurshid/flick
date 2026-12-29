// Refreshes what the build rendered from GitHub: the star, fork, and commit
// counts, and the latest release in the hero and the download section.
//
// The page works without this script; it then shows the numbers from the
// last deploy. A part GitHub doesn't answer (rate limit, network, timeout)
// keeps the built value. A release the build saw but GitHub no longer has
// (404, or no DMG) switches the download section back to build from source.

import { DMG, LATEST_CHECKSUM, OTHER_DOWNLOADS, RELEASES } from "../consts";
import { fetchGitHub, formatCount, formatDate, formatSize, versionOf, type Download, type Fetched, type Release } from "../lib/github";
import { setHeroRelease } from "./hero";

const CACHE_KEY = "flick-github-v4";
const CACHE_MS = 10 * 60 * 1000;
const TIMEOUT_MS = 8000;

// sessionStorage can be missing or throw (private windows, blocked site
// data), so the cache only saves requests; nothing depends on it.
function readCache(): Fetched | null {
  try {
    const raw = sessionStorage.getItem(CACHE_KEY);
    if (!raw) return null;
    const cached = JSON.parse(raw) as { at: number; data: Fetched };
    if (typeof cached.at !== "number" || Date.now() - cached.at > CACHE_MS) return null;
    const windows = cached.data?.release?.others?.windows;
    if (windows && (typeof windows.url !== "string" || !windows.url.endsWith(`/${OTHER_DOWNLOADS.windows}`))) {
      return null;
    }
    return cached.data;
  } catch {
    return null;
  }
}

function writeCache(data: Fetched): void {
  // Cache only complete answers, so a failed request is retried next time.
  if (!data.answered.repo || !data.answered.commits || !data.answered.release) return;
  try {
    sessionStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), data }));
  } catch {
    // Nothing to do.
  }
}

/** Sets every `[data-stat=name]`, and shows its `[data-stat-wrap=name]`. */
function setStat(name: string, text: string): void {
  for (const el of document.querySelectorAll<HTMLElement>(`[data-stat="${name}"]`)) el.textContent = text;
  for (const el of document.querySelectorAll<HTMLElement>(`[data-stat-wrap="${name}"]`)) el.hidden = false;
}

function setHref(selector: string, href: string): void {
  for (const link of document.querySelectorAll<HTMLAnchorElement>(selector)) link.href = href;
}

function setText(id: string, text: string): void {
  const el = document.getElementById(id);
  if (el) el.textContent = text;
}

function setWindowsRelease(file: Download | undefined): void {
  const available = Boolean(file);
  setHref('[data-release-file="windows"]', file ? file.url : RELEASES);
  for (const el of document.querySelectorAll<HTMLElement>('[data-release-file-sub="windows"]')) {
    el.textContent = available ? "64-bit" : "Build from source";
  }
  if (file) {
    const meta = file.size ? `installer, libmpv inside · ${formatSize(file.size)}` : "installer, libmpv inside";
    for (const el of document.querySelectorAll<HTMLElement>('[data-release-file-meta="windows"]')) {
      el.textContent = meta;
    }
  }
  for (const el of document.querySelectorAll<HTMLElement>('[data-release-available="windows"]')) {
    el.hidden = !available;
  }
  for (const el of document.querySelectorAll<HTMLElement>('[data-release-missing="windows"]')) {
    el.hidden = available;
  }
}

function showRelease(section: HTMLElement | null, release: Release | null): void {
  setHeroRelease(release);
  setWindowsRelease(release?.others?.windows);
  if (!release) {
    if (section) section.dataset.release = "none";
    setHref("[data-release-checksum]", LATEST_CHECKSUM);
    setStat("version", "Soon");
    setStat("released", "The first release is on its way");
    setText("hero-badge-text", "An early release, free and open source");
    return;
  }
  const version = versionOf(release);
  const date = release.published ? formatDate(release.published) : "";
  setStat("version", version);
  setStat("released", date ? `Released ${date}` : "Latest release");
  setText("hero-badge-text", `Flick ${version} is out`);

  setText("release-name", `Flick ${version}`);
  setText("release-date", date ? `· ${date}` : "");
  const meta = [DMG, "Apple silicon"];
  if (release.size) meta.push(formatSize(release.size));
  setText("release-meta", meta.join(" · "));
  setHref("[data-release-link]", release.url);
  setHref("[data-release-dmg]", release.dmgUrl);
  setHref("[data-release-checksum]", release.checksumUrl);
  for (const [platform, file] of Object.entries(release.others ?? {})) {
    if (file) setHref(`[data-release-file="${platform}"]`, file.url);
  }
  const wrap = document.getElementById("release-digest-wrap");
  if (release.digest && wrap) {
    setText("release-digest", release.digest);
    wrap.hidden = false;
  }
  if (section) section.dataset.release = "available";
}

function show(data: Fetched, section: HTMLElement | null, builtState: string): void {
  if (data.repo) {
    setStat("stars", formatCount(data.repo.stars));
    setStat("forks", formatCount(data.repo.forks));
    if (data.repo.pushedAt) setStat("pushed", formatDate(data.repo.pushedAt));
  }
  if (data.commits !== null) setStat("commits", formatCount(data.commits));
  if (data.answered.release) showRelease(section, data.release);
  else if (section) section.dataset.release = builtState;
}

export function refreshFromGitHub(): void {
  const section = document.getElementById("release");
  const builtState = section?.dataset.release ?? "none";

  const cached = readCache();
  if (cached) {
    show(cached, section, builtState);
    return;
  }

  // With no release in the built page, say that we're checking.
  if (section && builtState === "none") section.dataset.release = "pending";
  void fetchGitHub(TIMEOUT_MS).then((data) => {
    writeCache(data);
    show(data, section, builtState);
  });
}
