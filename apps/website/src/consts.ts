// Links and names used across the site. The release names are fixed by
// .github/workflows/release.yml: GitHub releases tagged vX.Y.Z, each with
// Flick-macOS-arm64.dmg and Flick-macOS-arm64.dmg.sha256.

export const SITE_URL = "https://flick.mohtasham.dev";
export const REPO = "MohtashamMurshid/flick";
export const GITHUB = `https://github.com/${REPO}`;
export const GETTING_STARTED = `${GITHUB}#getting-started`;
export const RELEASES = `${GITHUB}/releases`;
export const LATEST_RELEASE = `${RELEASES}/latest`;

export const DMG = "Flick-macOS-arm64.dmg";
export const LATEST_DMG = `${LATEST_RELEASE}/download/${DMG}`;
export const LATEST_CHECKSUM = `${LATEST_DMG}.sha256`;

/** `/install.sh` redirects to scripts/install-macos.sh on main; see vercel.json. */
export const INSTALL_COMMAND = `curl -fsSL ${SITE_URL}/install.sh | bash`;
export const INSTALL_SCRIPT = `${GITHUB}/blob/main/scripts/install-macos.sh`;

/** A file on the main branch, for documentation links. */
export const onGitHub = (path: string) => `${GITHUB}/blob/main/${path}`;
