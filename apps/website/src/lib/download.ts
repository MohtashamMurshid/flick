// What the hero's main button offers: the visitor's platform and the latest
// release decide it. The build renders it for a Mac with Apple silicon, the
// browser renders it again for the platform it detects, and both use this
// code, so they always agree.

import { GETTING_STARTED, GITHUB, type OtherPlatform } from "../consts";
import { formatSize, versionOf, type Release } from "./github";

export type Platform = "mac" | "intel-mac" | "windows" | "linux" | "mobile";

export interface HeroAction {
  kind: "download" | "source" | "github";
  href: string;
  label: string;
  /** The short line under the button. */
  note: string;
}

/** For example "vX.Y.Z · Apple silicon · 42 MB". */
export const releaseSummary = (release: Release, kind = "Apple silicon", size = release.size) =>
  [`v${versionOf(release)}`, kind, ...(size ? [formatSize(size)] : [])].join(" · ");

/** The hero's button for each platform that has its own file. */
const otherButtons: Record<OtherPlatform, { label: string; kind: string }> = {
  "intel-mac": { label: "Download for Mac", kind: "Intel" },
  windows: { label: "Download for Windows", kind: "64-bit installer" },
  linux: { label: "Download for Linux", kind: ".deb" },
};

const buildNotes: Record<Exclude<Platform, "mobile">, string> = {
  mac: "No Mac download right now",
  "intel-mac": "The Mac download needs Apple silicon",
  windows: "No Windows download right now",
  linux: "No Linux packages yet",
};

/** Never a dead button: without a release with a DMG, it links to building from source. */
export function heroAction(platform: Platform, release: Release | null): HeroAction {
  if (platform === "mobile") {
    return { kind: "github", href: GITHUB, label: "View on GitHub", note: "A desktop app for Mac, Windows, and Linux" };
  }
  if (platform === "mac" && release) {
    return { kind: "download", href: release.dmgUrl, label: "Download for Mac", note: releaseSummary(release) };
  }
  const other = platform === "mac" ? undefined : release?.others?.[platform];
  if (release && other) {
    const { label, kind } = otherButtons[platform as OtherPlatform];
    return { kind: "download", href: other.url, label, note: releaseSummary(release, kind, other.size) };
  }
  return { kind: "source", href: GETTING_STARTED, label: "Build from source", note: buildNotes[platform] };
}

/**
 * The platform from the user agent, best effort, or null when it's unclear.
 * Browsers on Apple silicon still say "Intel Mac OS X", so a Mac counts as
 * Apple silicon unless the browser says otherwise (see scripts/hero.ts).
 * iPadOS asks for desktop sites as a Mac with a touch screen.
 */
export function platformFromUserAgent(userAgent: string, touchPoints: number): Platform | null {
  if (/iPhone|iPad|iPod|Android/i.test(userAgent)) return "mobile";
  if (/Macintosh/i.test(userAgent)) return touchPoints > 1 ? "mobile" : "mac";
  if (/Windows/i.test(userAgent)) return "windows";
  if (/Linux|X11|CrOS/i.test(userAgent)) return "linux";
  return null;
}
