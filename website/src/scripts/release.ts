// Asks GitHub for the latest release and fills in the download section.
//
// The section's HTML starts in the "none" state (build from source). This
// switches it to "pending" while it asks, then to "available" when the latest
// release has the macOS DMG, or back to "none" when there is no release (404),
// no DMG, or the request fails (offline, rate-limited, blocked).

import { DMG, REPO } from "../consts";

const API = `https://api.github.com/repos/${REPO}/releases/latest`;
const CACHE_KEY = "flick-release-v1";
const CACHE_MS = 10 * 60 * 1000;
const TIMEOUT_MS = 8000;

interface Release {
  tag: string;
  url: string;
  published: string | null;
  size: number | null;
  digest: string | null;
}

interface GitHubAsset {
  name?: unknown;
  size?: unknown;
  digest?: unknown;
}

/** Keeps the fields the page shows; null means there is no usable release. */
function summarize(json: unknown): Release | null {
  if (!json || typeof json !== "object") return null;
  const release = json as Record<string, unknown>;
  if (typeof release.tag_name !== "string") return null;
  const assets = Array.isArray(release.assets) ? (release.assets as GitHubAsset[]) : [];
  const dmg = assets.find((asset) => asset && asset.name === DMG);
  if (!dmg) return null;
  return {
    tag: release.tag_name,
    url: typeof release.html_url === "string" ? release.html_url : `https://github.com/${REPO}/releases/latest`,
    published: typeof release.published_at === "string" ? release.published_at : null,
    size: typeof dmg.size === "number" ? dmg.size : null,
    // GitHub reports each asset's digest as "sha256:<hex>".
    digest: typeof dmg.digest === "string" && /^sha256:[0-9a-f]{64}$/.test(dmg.digest) ? dmg.digest.slice(7) : null,
  };
}

async function fetchRelease(): Promise<Release | null> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), TIMEOUT_MS);
  try {
    const response = await fetch(API, {
      headers: { Accept: "application/vnd.github+json" },
      signal: controller.signal,
    });
    if (response.status === 404) return null; // No release published yet.
    if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
    return summarize(await response.json());
  } finally {
    window.clearTimeout(timeout);
  }
}

// sessionStorage can be missing or throw (private windows, blocked site data),
// so the cache is a best-effort saving of one request per visit.
function readCache(): Release | null | undefined {
  try {
    const raw = sessionStorage.getItem(CACHE_KEY);
    if (!raw) return undefined;
    const cached = JSON.parse(raw) as { at: number; release: Release | null };
    if (typeof cached.at !== "number" || Date.now() - cached.at > CACHE_MS) return undefined;
    return cached.release;
  } catch {
    return undefined;
  }
}

function writeCache(release: Release | null): void {
  try {
    sessionStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), release }));
  } catch {
    // Nothing to do: the next visit asks again.
  }
}

const formatDate = (iso: string) => {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat("en", { year: "numeric", month: "long", day: "numeric" }).format(date);
};

function setText(id: string, text: string): void {
  const element = document.getElementById(id);
  if (element) element.textContent = text;
}

function show(section: HTMLElement, release: Release | null): void {
  if (!release) {
    section.dataset.release = "none";
    return;
  }
  const version = release.tag.replace(/^v/, "");
  setText("release-name", `Flick ${version}`);
  setText("release-date", release.published ? `· ${formatDate(release.published)}` : "");
  const meta = [DMG, "Apple silicon"];
  if (release.size) meta.push(`${Math.round(release.size / 1e6)} MB`);
  setText("release-meta", meta.join(" · "));

  const notes = document.getElementById("release-notes");
  if (notes instanceof HTMLAnchorElement) notes.href = release.url;

  if (release.digest) {
    setText("release-digest", release.digest);
    const wrap = document.getElementById("release-digest-wrap");
    if (wrap) wrap.hidden = false;
  }

  setText("hero-badge-text", `Flick ${version} for Mac is out`);
  section.dataset.release = "available";
}

export function showLatestRelease(): void {
  const section = document.getElementById("release");
  if (!section) return;

  const cached = readCache();
  if (cached !== undefined) {
    show(section, cached);
    return;
  }

  section.dataset.release = "pending";
  fetchRelease()
    .then((release) => {
      writeCache(release);
      show(section, release);
    })
    .catch(() => {
      // Not cached, so the next visit asks again.
      show(section, null);
    });
}
