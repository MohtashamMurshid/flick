// Links and names used across the site. The release names are fixed by
// .github/workflows/release.yml: GitHub releases tagged vX.Y.Z, each with
// Flick-macOS-arm64.dmg and Flick-macOS-arm64.dmg.sha256, and usually the
// other platforms' files in OTHER_DOWNLOADS.

export const SITE_URL = "https://flick.mohtasham.dev";
export const REPO = "MohtashamMurshid/flick";
export const GITHUB = `https://github.com/${REPO}`;
export const GETTING_STARTED = `${GITHUB}#getting-started`;
export const RELEASES = `${GITHUB}/releases`;
export const LATEST_RELEASE = `${RELEASES}/latest`;

export const DMG = "Flick-macOS-arm64.dmg";
export const LATEST_DMG = `${LATEST_RELEASE}/download/${DMG}`;
export const LATEST_CHECKSUM = `${LATEST_DMG}.sha256`;

/** The other platforms' files. A failed build leaves one out of a release. */
export const OTHER_DOWNLOADS = {
  "intel-mac": "Flick-macOS-x86_64.dmg",
  windows: "Flick-Windows-x86_64-setup.exe",
  linux: "Flick-Linux-amd64.deb",
} as const;
export type OtherPlatform = keyof typeof OTHER_DOWNLOADS;

/** `/install.sh` redirects to scripts/install-macos.sh on main; see vercel.json. */
export const INSTALL_COMMAND = `curl -fsSL ${SITE_URL}/install.sh | bash`;
export const INSTALL_SCRIPT = `${GITHUB}/blob/main/scripts/install-macos.sh`;

/** A file on the main branch, for documentation links. */
export const onGitHub = (path: string) => `${GITHUB}/blob/main/${path}`;
