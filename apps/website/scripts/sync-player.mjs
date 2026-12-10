// Copies Flick's browser player from packages/player, the single source
// shared with the stream page Flick serves (crates/flick-cast). Run
// `npm run sync-player` after changing it and commit the copies: the site
// deploys from this folder alone, so it can't read packages/player at build
// time. `npm run check-player` fails when a copy is stale, and so does
// `cargo test -p flick-cast`.
import { copyFileSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const site = join(dirname(fileURLToPath(import.meta.url)), "..");
const player = join(site, "..", "..", "packages", "player");
const files = ["flick-player.js", "flick-player.css", "flick-player.d.ts"];

const check = process.argv.includes("--check");
let stale = 0;
for (const file of files) {
  const from = join(player, file);
  const to = join(site, "src", "player", file);
  if (check) {
    let copy = null;
    try {
      copy = readFileSync(to);
    } catch {
      // Missing counts as stale.
    }
    if (!copy || !readFileSync(from).equals(copy)) {
      console.error(`src/player/${file} differs from packages/player/${file}`);
      stale++;
    }
  } else {
    copyFileSync(from, to);
    console.log(`packages/player/${file} -> src/player/${file}`);
  }
}
if (stale) {
  console.error("Run `npm run sync-player` and commit the copies.");
  process.exit(1);
}
