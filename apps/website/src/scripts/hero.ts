// The hero's main button: the DMG on a Mac with Apple silicon, building from
// source on other computers, and GitHub on phones and tablets. The built page
// shows the Mac download (or building from source when there was no release),
// so the button works without this script.

import { heroAction, platformFromUserAgent, type Platform } from "../lib/download";
import type { Release } from "../lib/github";

let platform: Platform = "mac";
let release: Release | null = null;

interface UADataNavigator {
  userAgentData?: { getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string }> };
}

function render(): void {
  const cta = document.getElementById("hero-cta");
  const link = document.getElementById("hero-download") as HTMLAnchorElement | null;
  const label = document.getElementById("hero-download-label");
  const note = document.getElementById("hero-download-note");
  if (!cta || !link || !label || !note) return;
  const action = heroAction(platform, release);
  cta.dataset.kind = action.kind;
  link.href = action.href;
  label.textContent = action.label;
  note.textContent = action.note;
}

/** Called by scripts/github.ts with the latest release, or null when there's none with a DMG. */
export function setHeroRelease(latest: Release | null): void {
  release = latest;
  render();
}

export function setUpHero(): void {
  const cta = document.getElementById("hero-cta");
  if (!cta) return;
  try {
    release = cta.dataset.release ? (JSON.parse(cta.dataset.release) as Release) : null;
  } catch {
    release = null;
  }

  platform = platformFromUserAgent(navigator.userAgent, navigator.maxTouchPoints ?? 0) ?? "mac";
  render();

  // Chromium browsers can tell an Intel Mac from Apple silicon; others can't,
  // so they keep the download.
  const getHints = (navigator as Navigator & UADataNavigator).userAgentData?.getHighEntropyValues;
  if (platform !== "mac" || !getHints) return;
  getHints
    .call((navigator as Navigator & UADataNavigator).userAgentData, ["architecture"])
    .then(({ architecture }) => {
      if (architecture === "x86") {
        platform = "intel-mac";
        render();
      }
    })
    .catch(() => {});
}
