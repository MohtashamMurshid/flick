// What the site shows from GitHub's REST API: the repository's numbers and
// the latest release. The same code runs at build time (to render the page)
// and in the browser (to refresh it), so the two always agree.

import { DMG, OTHER_DOWNLOADS, REPO, type OtherPlatform } from "../consts";

const API = `https://api.github.com/repos/${REPO}`;

export interface Repo {
  stars: number;
  forks: number;
  pushedAt: string | null;
}

export interface Release {
  tag: string;
  url: string;
  /** This release's own files, so a newer release can't swap them under the version shown. */
  dmgUrl: string;
  checksumUrl: string;
  published: string | null;
  size: number | null;
  digest: string | null;
  /** The release's files for other platforms, where it has them. */
  others: Partial<Record<OtherPlatform, Download>>;
}

export interface Download {
  url: string;
  size: number | null;
}

export interface GitHubData {
  repo: Repo | null;
  commits: number | null;
  release: Release | null;
}

type Json = Record<string, unknown>;

const isObject = (value: unknown): value is Json => typeof value === "object" && value !== null;
const count = (value: unknown) => (typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null);

export function summarizeRepo(json: unknown): Repo | null {
  if (!isObject(json)) return null;
  const stars = count(json.stargazers_count);
  const forks = count(json.forks_count);
  if (stars === null || forks === null) return null;
  return { stars, forks, pushedAt: typeof json.pushed_at === "string" ? json.pushed_at : null };
}

/** The latest release, or null when it has no macOS DMG. */
export function summarizeRelease(json: unknown): Release | null {
  if (!isObject(json) || typeof json.tag_name !== "string") return null;
  const assets = Array.isArray(json.assets) ? json.assets.filter(isObject) : [];
  const dmg = assets.find((asset) => asset.name === DMG);
  if (!dmg) return null;
  const tag = json.tag_name;
  const url = typeof json.html_url === "string" ? json.html_url : `https://github.com/${REPO}/releases/tag/${encodeURIComponent(tag)}`;
  // Only GitHub's own download address for this repository, else build it from the tag.
  const downloads = `https://github.com/${REPO}/releases/download/`;
  const assetUrl = (asset: Json, name: string) =>
    typeof asset.browser_download_url === "string" && asset.browser_download_url.startsWith(downloads)
      ? asset.browser_download_url
      : `${downloads}${encodeURIComponent(tag)}/${name}`;
  const checksum = assets.find((asset) => asset.name === `${DMG}.sha256`);
  const others: Partial<Record<OtherPlatform, Download>> = {};
  for (const [platform, name] of Object.entries(OTHER_DOWNLOADS) as [OtherPlatform, string][]) {
    const asset = assets.find((asset) => asset.name === name);
    if (asset) others[platform] = { url: assetUrl(asset, name), size: count(asset.size) };
  }
  return {
    tag,
    url,
    dmgUrl: assetUrl(dmg, DMG),
    // A release without the checksum file links to its page instead.
    checksumUrl: checksum ? assetUrl(checksum, `${DMG}.sha256`) : url,
    published: typeof json.published_at === "string" ? json.published_at : null,
    size: count(dmg.size),
    // GitHub reports each asset's digest as "sha256:<hex>".
    digest: typeof dmg.digest === "string" && /^sha256:[0-9a-f]{64}$/.test(dmg.digest) ? dmg.digest.slice(7) : null,
    others,
  };
}

/**
 * The number of commits on the default branch. Asking for one commit per page
 * makes the page number of the `rel="last"` link equal to the commit count.
 * Without the header (one commit, or a proxy that drops it) the count is
 * unknown, except for an empty repository.
 */
export function commitsFromLink(link: string | null, firstPageLength: number): number | null {
  if (!link) return firstPageLength === 0 ? 0 : null;
  const last = /[?&]page=(\d+)[^>]*>;\s*rel="last"/.exec(link);
  return last ? Number(last[1]) : null;
}

interface Request {
  signal: AbortSignal;
  /** Build time only: a token raises GitHub's limit from 60 to 5,000 requests an hour. */
  token?: string;
}

async function get(path: string, { signal, token }: Request): Promise<Response> {
  const headers: Record<string, string> = { Accept: "application/vnd.github+json" };
  if (token) headers.Authorization = `Bearer ${token}`;
  return fetch(`${API}${path}`, { headers, signal });
}

export async function fetchRepo(request: Request): Promise<Repo | null> {
  const response = await get("", request);
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  return summarizeRepo(await response.json());
}

export async function fetchCommits(request: Request): Promise<number | null> {
  const response = await get("/commits?per_page=1", request);
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  const page = await response.json();
  return commitsFromLink(response.headers.get("link"), Array.isArray(page) ? page.length : 0);
}

/** Null when there is no release yet (404) or it has no DMG; throws on errors. */
export async function fetchRelease(request: Request): Promise<Release | null> {
  const response = await get("/releases/latest", request);
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  return summarizeRelease(await response.json());
}

export interface Fetched extends GitHubData {
  /** Which parts GitHub answered. A part that failed is null and false here. */
  answered: { repo: boolean; commits: boolean; release: boolean };
}

/**
 * Everything at once. Never throws: a part that fails (rate limit, network,
 * timeout) is left null, so one failed request doesn't hide the others.
 */
export async function fetchGitHub(timeoutMs: number, token?: string): Promise<Fetched> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  const request = { signal: controller.signal, token };
  try {
    const [repo, commits, release] = await Promise.allSettled([
      fetchRepo(request),
      fetchCommits(request),
      fetchRelease(request),
    ]);
    const value = <T,>(result: PromiseSettledResult<T | null>) => (result.status === "fulfilled" ? result.value : null);
    return {
      repo: value(repo),
      commits: value(commits),
      release: value(release),
      answered: {
        repo: repo.status === "fulfilled",
        commits: commits.status === "fulfilled",
        release: release.status === "fulfilled",
      },
    };
  } finally {
    clearTimeout(timer);
  }
}

// Formatting, shared so the build and the browser print the same text. Dates
// use UTC so a release made late in the day shows the same date everywhere.

export const formatCount = (n: number) =>
  n < 10000 ? new Intl.NumberFormat("en").format(n) : new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 1 }).format(n);

export const formatDate = (iso: string) => {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return new Intl.DateTimeFormat("en", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" }).format(date);
};

export const formatSize = (bytes: number) => `${Math.round(bytes / 1e6)} MB`;

export const versionOf = (release: Release) => release.tag.replace(/^v/, "");
