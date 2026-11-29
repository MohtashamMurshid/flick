# Flick website

The site at [flick.mohtasham.dev](https://flick.mohtasham.dev): one landing page and a 404 page, built with [Astro](https://astro.build) into static HTML, CSS, and a little JavaScript. Nothing outside this folder depends on it.

## Develop

Needs Node.js 24.

```sh
cd apps/website
npm ci
npm run dev       # http://localhost:4321
npm run build     # writes dist/
npm run preview   # serves dist/
```

The scripts set `ASTRO_TELEMETRY_DISABLED=1`, so Astro sends no usage data.

## Layout

| Path | What it is |
| --- | --- |
| `src/pages/index.astro` | The landing page, assembled from the components |
| `src/components/` | One component per section (`Hero`, `Facts`, `Features`, `Screenshots`, `Player`, `Download`, `OpenSource`, `Docs`, `Footer`), and `InstallCommand`, the `curl` line with its copy button |
| `src/consts.ts` | Repository, release, and install-script URLs |
| `src/lib/github.ts` | Reads stars, forks, commits, and the latest release from GitHub's API, and formats them; used by the build and the browser |
| `src/scripts/github.ts` | Refreshes those numbers and the download section in the browser |
| `src/scripts/tabs.ts`, `copy.ts` | The screenshot tabs and the copy buttons |
| `src/styles/global.css` | All styles, with light and dark colors as custom properties |
| `public/fonts/` | Geist and Geist Mono as Latin-subset WOFF2, from `packages/brand/fonts` (SIL OFL) |
| `public/images/` | Brand SVGs and the app icon, copied from `packages/brand` by `npm run sync-brand`, WebP copies of `docs/screenshots/release`, and the social preview |
| `vercel.json` | Build settings, the `/install.sh` redirect, and security and cache headers |

Copy in the features, player, and download sections comes from the [README](../../README.md), the [user guide](../../docs/USER_GUIDE.md), and [IINA parity](../../docs/IINA_PARITY.md). When those change, change the site to match, and don't claim anything they don't.

## Numbers from GitHub, and the download section

The build asks GitHub's API for the repository (stars, forks, last push), the commit count, and the latest release, and renders them: the star count on the GitHub button, the "Built in the open" panel, the hero badge, and the download section. In the browser, `src/scripts/github.ts` asks again and updates them, caching the answer in `sessionStorage` for ten minutes, so the page stays current between deploys.

- When the latest release has `Flick-macOS-arm64.dmg`, the download section shows that release's version, date, size, and SHA-256 digest. The button and the checksum link point at that release's own files (`releases/download/vX.Y.Z/…`), not `releases/latest`, so a newer release can't swap the file under the version shown.
- When there is no release (404) or it has no DMG, the section links to building from source instead, so it never shows a dead button.
- When GitHub doesn't answer (rate limit, network, timeout), the page keeps what the build rendered. A number the build couldn't get shows a dash.

Unauthenticated requests are limited to 60 an hour per IP address. To make builds immune to that, set `GITHUB_TOKEN` when building, for example `GITHUB_TOKEN=$(gh auth token) npm run build` locally, or a read-only fine-grained token as a Vercel environment variable. The token is used only for the build's requests and never reaches the page.

`/install.sh` is a temporary (307) redirect to [`scripts/install-macos.sh`](../../scripts/install-macos.sh) on `main`, so `curl -fsSL https://flick.mohtasham.dev/install.sh | bash` always runs the current script.

## Images and fonts

Regenerate the WebP screenshots after the release screenshots change:

```sh
for n in mac-home windows-player gnome-home; do
  cwebp -q 82 -alpha_q 100 -m 6 ../../docs/screenshots/release/$n.png -o public/images/$n-1650.webp
  cwebp -q 80 -alpha_q 100 -m 6 -resize 960 0 ../../docs/screenshots/release/$n.png -o public/images/$n-960.webp
done
```

The fonts are subset with fontTools (`pip install fonttools brotli`):

```sh
pyftsubset ../../packages/brand/fonts/Geist.ttf --flavor=woff2 --layout-features='*' \
  --unicodes='U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+2000-206F,U+2074,U+20AC,U+2122,U+2190-2199,U+21E7,U+2212,U+2215,U+00D7' \
  --output-file=public/fonts/Geist.woff2
```

Do the same for `GeistMono.ttf`.

## Privacy

The site sets no cookies and loads nothing from other hosts except GitHub's API, which it asks three things: the repository, the commit count, and the latest release. The Content-Security-Policy in `vercel.json` enforces that, and forbids inline scripts and styles; `astro.config.mjs` keeps Astro from inlining them.

## Deploy

The site is the Vercel project `flick` in the `mohtashams-projects` team, with `flick.mohtasham.dev` as its domain. It deploys from the command line, not from Git:

```sh
cd apps/website
vercel deploy --prod --scope mohtashams-projects
```

To deploy on every push to `main` instead, connect the repository in the project's settings and set its Root Directory to `apps/website`.
