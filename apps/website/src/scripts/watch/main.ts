// flick.mohtasham.dev/watch: pair with a Flick, list its library, and play
// from it. Routes live in the query string (`?view=all`, `?show=…`,
// `?v=<id>`), so Back and reload work; a server address arrives in the
// fragment (`#server=<name>:<port>`), which never reaches the web host.

import { renderConnect } from "./connect";
import { renderLibrary, type View } from "./library";
import { openPlayer } from "./player";
import { Server, ServerError, loadSaved, parseAddress, save, type Library, type Saved } from "./server";
import { h, icon } from "./ui";

type Route = View | { view: "play"; id: string };

const root = document.getElementById("watch") as HTMLElement;

/** Library listings older than this are fetched again when the page returns. */
const STALE_MS = 30_000;

let server: Server | null = null;
let library: Library | null = null;
let fetched = 0;
let ticket = "";
let query = "";
let closePlayer: (() => void) | null = null;

function readRoute(): Route {
  const params = new URLSearchParams(location.search);
  const id = params.get("v");
  if (id) return { view: "play", id };
  const show = params.get("show");
  if (show) return { view: "show", show };
  const view = params.get("view");
  if (view === "all" || view === "shows") return { view };
  return { view: "home" };
}

function routeUrl(route: Route): string {
  const params = new URLSearchParams();
  if (route.view === "play") params.set("v", route.id);
  else if (route.view === "show") params.set("show", route.show);
  else if (route.view !== "home") params.set("view", route.view);
  const search = params.toString();
  return `${location.pathname}${search ? `?${search}` : ""}`;
}

function go(route: Route, replace = false): void {
  const url = routeUrl(route);
  if (replace) history.replaceState(null, "", url);
  else history.pushState(null, "", url);
  render();
}

function libraryView(route: Route): View {
  return route.view === "play" ? { view: "home" } : route;
}

function render(): void {
  if (!server || !library) return;
  const route = readRoute();
  if (route.view === "play") {
    if (!closePlayer) {
      const video = library.videos.find((each) => each.id === route.id);
      if (!video) {
        go({ view: "home" }, true);
        return;
      }
      if (!root.firstChild) drawLibrary({ view: "home" });
      closePlayer = openPlayer({
        server,
        library,
        video,
        onClose: () => {
          if (history.state?.fromLibrary) history.back();
          else go({ view: "home" }, true);
        },
        onSignedOut: signOut,
      });
    }
    return;
  }
  if (closePlayer) {
    closePlayer();
    closePlayer = null;
    refresh(true);
  }
  drawLibrary(libraryView(route));
  document.title = "Watch – Flick";
}

function drawLibrary(view: View): void {
  if (!server || !library) return;
  renderLibrary(root, {
    server,
    library,
    ticket,
    view,
    query,
    go: (next) => {
      query = "";
      go(next);
      window.scrollTo(0, 0);
    },
    play: (video) => {
      history.pushState({ fromLibrary: true }, "", routeUrl({ view: "play", id: video.id }));
      render();
    },
    search: (text) => {
      query = text;
      drawLibrary(libraryView(readRoute()));
    },
    signOut,
    refresh: () => refresh(false),
  });
}

/** Fetches the listing again; `quietly` keeps the old one on failure. */
async function refresh(quietly: boolean): Promise<void> {
  if (!server) return;
  try {
    const [next, nextTicket] = await Promise.all([server.library(), server.ticket()]);
    library = next;
    ticket = nextTicket;
    fetched = Date.now();
    if (!closePlayer) drawLibrary(libraryView(readRoute()));
  } catch (error) {
    if (error instanceof ServerError && error.status === 401) signOut();
    else if (!quietly) showUnreachable(error);
  }
}

function showUnreachable(error: unknown): void {
  const saved = loadSaved();
  const retry = h("button", { type: "button", class: "w-button w-button-primary" }, icon("refresh"), "Try Again");
  retry.addEventListener("click", () => {
    retry.disabled = true;
    start(saved!);
  });
  const other = h("button", { type: "button", class: "w-button" }, "Use Another Computer");
  other.addEventListener("click", signOut);
  const reason =
    error instanceof ServerError && error.status !== 0
      ? error.message
      : `Check that this device is connected to Tailscale and that Flick is running on ${saved?.name ?? "that computer"} with browsers allowed.`;
  root.replaceChildren(
    h(
      "main",
      { class: "w-connect", id: "main" },
      h(
        "div",
        { class: "w-connect-card" },
        h("img", { class: "w-connect-icon", src: "/images/flick-icon.svg", alt: "", width: 64, height: 64 }),
        h("h1", {}, `Can't reach ${saved?.name ?? "your Flick"}`),
        h("p", { class: "w-lede" }, reason),
        h("div", { class: "w-actions" }, retry, other),
        h("p", { class: "w-fine" }, saved?.address ?? ""),
      ),
    ),
  );
}

function signOut(): void {
  const address = server?.address ?? loadSaved()?.address ?? null;
  closePlayer?.();
  closePlayer = null;
  server = null;
  library = null;
  save(null);
  history.replaceState(null, "", location.pathname);
  connect(address);
}

function connect(address: string | null): void {
  document.title = "Connect – Flick";
  renderConnect(root, address, (saved) => {
    save(saved);
    history.replaceState(null, "", location.pathname);
    start(saved);
  });
}

async function start(saved: Saved): Promise<void> {
  server = new Server(saved.address, saved.token);
  root.setAttribute("aria-busy", "true");
  try {
    const [next, nextTicket] = await Promise.all([server.library(), server.ticket()]);
    library = next;
    ticket = nextTicket;
    fetched = Date.now();
    if (library.server_name !== saved.name) save({ ...saved, name: library.server_name });
    render();
  } catch (error) {
    if (error instanceof ServerError && error.status === 401) {
      signOut();
    } else {
      showUnreachable(error);
    }
  } finally {
    root.removeAttribute("aria-busy");
  }
}

window.addEventListener("popstate", render);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && Date.now() - fetched > STALE_MS && !closePlayer) refresh(true);
});
document.addEventListener("keydown", (event) => {
  const target = event.target as HTMLElement | null;
  const typing = target && (target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName));
  if (!typing && !closePlayer && (event.key === "/" || (event.key === "k" && (event.metaKey || event.ctrlKey)))) {
    const search = root.querySelector<HTMLInputElement>(".w-search-input");
    if (search) {
      event.preventDefault();
      search.focus();
    }
  }
});

const fromLink = location.hash.startsWith("#server=") ? parseAddress(location.hash) : null;
const saved = loadSaved();
if (location.hash) history.replaceState(null, "", location.pathname + location.search);
if (saved && (!fromLink || fromLink === saved.address)) start(saved);
else connect(fromLink ?? saved?.address ?? null);
