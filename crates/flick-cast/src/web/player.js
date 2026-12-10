// Flick's player page. A link Flick streams on the network opens here in a
// browser. The page plays the original file when this browser can, else the
// HLS conversion Flick makes as it plays. The controls are Flick's browser
// player (packages/player); the server puts the configuration in
// #flick-config, see crates/flick-cast/src/browser.rs.
import { FlickPlayer } from "/web/flick-player.js";

const config = JSON.parse(document.getElementById("flick-config").textContent);

const STOPPED =
  "Flick stopped streaming this video. To watch it again, start streaming it in Flick and open the new link.";
const UNPLAYABLE =
  "This browser can't play this video, and Flick couldn't convert it. In Flick, choose Stream Converted, then open its link here.";
const LOST = "The connection to Flick was lost.";
const STREAM_FAILED = "This browser couldn't play Flick's stream.";
const CONVERTED = "Converted for this browser";

let hlsScript = null;
function loadHls() {
  if (!hlsScript) {
    hlsScript = new Promise((resolve, reject) => {
      const script = document.createElement("script");
      script.src = config.hlsjs;
      script.onload = () => resolve(window.Hls);
      script.onerror = () => {
        hlsScript = null;
        reject(new Error("hls.js did not load"));
      };
      document.head.append(script);
    });
  }
  return hlsScript;
}

// Whether Flick still serves `url`; a stopped stream doesn't answer.
async function served(url) {
  try {
    const response = await fetch(url, { method: "HEAD", cache: "no-store" });
    return response.status !== 404;
  } catch {
    return false;
  }
}

const reload = { label: "Reload", primary: true, onSelect: () => location.reload() };

function fail(text, actions = []) {
  player.detach();
  player.setStatus("");
  player.showMessage(text, actions);
}

// What is playing, to ask Flick whether it still serves it.
let current = null;

// After playback started: a stopped stream, or a lost connection.
async function failed() {
  if (await served(current)) fail(LOST, [reload]);
  else fail(STOPPED);
}

const player = new FlickPlayer(document.getElementById("player"), {
  title: config.title || "Flick",
  loadHls,
  onFailure: failed,
  // Stuck loading: a stopped stream says so at once.
  onStall: async () => {
    if (!(await served(current))) fail(STOPPED);
  },
});
if (config.title) document.title = `${config.title} – Flick`;

function canPlayOriginal() {
  if (config.unplayable) return false;
  const type = config.codecs ? `${config.mime}; codecs="${config.codecs}"` : config.mime;
  return player.video.canPlayType(type) !== "";
}

// The file as it is; false when this browser can't play it.
async function playOriginal(from) {
  current = config.src;
  try {
    await player.load({ src: config.src, start: from, expectVideo: Boolean(config.video) });
    player.setStatus("");
    return true;
  } catch (error) {
    if (error.kind === "aborted") return true;
    return false;
  }
}

async function convert(from, triedOriginal) {
  current = config.converted;
  try {
    await player.load({ src: config.converted, hls: true, start: from });
    player.setStatus(CONVERTED);
  } catch (error) {
    if (error.kind === "aborted") return;
    if (error.status === 404) fail(STOPPED);
    else if (!triedOriginal && (await playOriginal(from))) return;
    else fail(UNPLAYABLE);
  }
}

async function start() {
  if (config.stream) {
    current = config.stream;
    try {
      await player.load({ src: config.stream, hls: true });
    } catch (error) {
      if (error.kind !== "aborted") fail(error.status === 404 ? STOPPED : STREAM_FAILED, error.status === 404 ? [] : [reload]);
    }
  } else if (config.converted && !canPlayOriginal()) {
    await convert(0, false);
  } else if (!(await playOriginal(0))) {
    if (!(await served(config.src))) fail(STOPPED);
    else if (config.converted) await convert(0, true);
    else fail(UNPLAYABLE);
  }
}

start();
