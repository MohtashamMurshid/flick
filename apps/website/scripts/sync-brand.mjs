// Copies the brand files the site uses from packages/brand, the single source
// shared with the desktop app. Run `npm run sync-brand` after changing them and
// commit the copies: the site deploys from this folder alone, so it can't read
// packages/brand at build time.
import { copyFileSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const brand = join(site, "..", "..", "packages", "brand");

// Source in packages/brand -> copy in public/images.
const files = {
  "flick-horizontal-color.svg": "flick-logo.svg",
  "flick-horizontal-reversed.svg": "flick-logo-reversed.svg",
  "flick-app-icon.svg": "favicon.svg",
  "flick-macos-icon.svg": "flick-icon.svg",
};

const check = process.argv.includes("--check");
let stale = 0;
for (const [source, copy] of Object.entries(files)) {
  const from = join(brand, source);
  const to = join(site, "public", "images", copy);
  if (check) {
    if (!readFileSync(from).equals(readFileSync(to))) {
      console.error(`public/images/${copy} differs from packages/brand/${source}`);
      stale++;
    }
  } else {
    copyFileSync(from, to);
    console.log(`packages/brand/${source} -> public/images/${copy}`);
  }
}
if (stale) {
  console.error("Run `npm run sync-brand` and commit the copies.");
  process.exit(1);
}
