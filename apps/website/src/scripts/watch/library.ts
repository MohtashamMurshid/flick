// The library: Home, All Videos, and Shows, laid out like Flick's own
// library, with cards that open the player.

import { resolutionBadge } from "./codecs";
import type { Library, Server, Video } from "./server";
import { displayTitle, episodeLabel, episodeTitle, h, hue, icon, progressLine, watchedFraction } from "./ui";

export type View = { view: "home" } | { view: "all" } | { view: "shows" } | { view: "show"; show: string };

export interface LibraryContext {
  server: Server;
  library: Library;
  ticket: string;
  view: View;
  query: string;
  go: (view: View) => void;
  play: (video: Video) => void;
  search: (query: string) => void;
  signOut: () => void;
  refresh: () => void;
}

const NAV: { view: View["view"]; label: string; icon: string }[] = [
  { view: "home", label: "Home", icon: "home" },
  { view: "all", label: "All Videos", icon: "videos" },
  { view: "shows", label: "Shows", icon: "shows" },
];

const byTitle = (a: Video, b: Video) =>
  displayTitle(a).localeCompare(displayTitle(b), undefined, { numeric: true, sensitivity: "base" });

const byEpisode = (a: Video, b: Video) =>
  (a.episode?.season ?? 0) - (b.episode?.season ?? 0) || (a.episode?.number ?? 0) - (b.episode?.number ?? 0) || byTitle(a, b);

/** Shows by name, each with its episodes in order. */
function shows(videos: Video[]): Map<string, Video[]> {
  const found = new Map<string, Video[]>();
  for (const video of videos) {
    if (!video.episode) continue;
    const list = found.get(video.episode.show) ?? [];
    list.push(video);
    found.set(video.episode.show, list);
  }
  for (const list of found.values()) list.sort(byEpisode);
  return new Map([...found].sort(([a], [b]) => a.localeCompare(b, undefined, { sensitivity: "base" })));
}

function continueWatching(videos: Video[]): Video[] {
  return videos
    .filter((video) => video.complete && watchedFraction(video) !== null)
    .sort((a, b) => (b.resume?.updated ?? 0) - (a.resume?.updated ?? 0));
}

function thumb(context: LibraryContext, video: Video, poster: Video = video): HTMLElement {
  const box = h("span", { class: "w-thumb" });
  if (poster.poster) {
    const image = h("img", {
      src: context.server.poster(context.ticket, poster.id),
      alt: "",
      loading: "lazy",
      decoding: "async",
    });
    image.addEventListener("error", () => image.replaceWith(placeholder(poster)), { once: true });
    box.append(image);
  } else {
    box.append(placeholder(poster));
  }
  const badge = resolutionBadge(video);
  if (badge) box.append(h("span", { class: "w-badge" }, badge));
  const fraction = watchedFraction(video);
  if (fraction !== null) {
    const bar = h("span", { class: "w-progress-fill" });
    bar.style.setProperty("--fraction", String(fraction));
    box.append(h("span", { class: "w-progress" }, bar));
  }
  return box;
}

function placeholder(video: Video): HTMLElement {
  const title = video.episode?.show ?? displayTitle(video);
  const node = h("span", { class: "w-placeholder" }, icon("film"));
  node.style.setProperty("--hue", String(hue(title)));
  return node;
}

function card(context: LibraryContext, video: Video, options: { episode?: boolean } = {}): HTMLElement {
  const title =
    options.episode && video.episode
      ? `${video.episode.number}. ${episodeTitle(video)}`
      : video.episode
        ? `${video.episode.show} · ${episodeLabel(video)}`
        : displayTitle(video);
  const button = h(
    "button",
    { type: "button", class: "w-card", disabled: !video.complete && !context.library.capabilities.includes("stream-incomplete") },
    thumb(context, video),
    h("span", { class: "w-card-title" }, title),
    h("span", { class: "w-card-meta" }, progressLine(video)),
  );
  button.addEventListener("click", () => context.play(video));
  return button;
}

function showCard(context: LibraryContext, name: string, episodes: Video[]): HTMLElement {
  const poster = episodes.find((episode) => episode.poster) ?? episodes[0];
  const next = episodes.find((episode) => !episode.resume?.finished) ?? episodes[0];
  const button = h(
    "button",
    { type: "button", class: "w-card" },
    thumb(context, next, poster),
    h("span", { class: "w-card-title" }, name),
    h("span", { class: "w-card-meta" }, `${episodes.length} episode${episodes.length === 1 ? "" : "s"}`),
  );
  button.addEventListener("click", () => context.go({ view: "show", show: name }));
  return button;
}

function section(title: string, cards: HTMLElement[], options: { wide?: boolean; action?: HTMLElement } = {}): HTMLElement {
  return h(
    "section",
    { class: "w-section" },
    h("div", { class: "w-section-head" }, h("h2", {}, title), options.action),
    h("div", { class: options.wide ? "w-grid w-grid-wide" : "w-grid" }, ...cards),
  );
}

function empty(title: string, text: string, action?: HTMLElement): HTMLElement {
  return h("div", { class: "w-empty" }, icon("film"), h("h2", {}, title), h("p", {}, text), action);
}

function link(label: string, onSelect: () => void): HTMLElement {
  const button = h("button", { type: "button", class: "w-link" }, label);
  button.addEventListener("click", onSelect);
  return button;
}

function content(context: LibraryContext): { title: string; nodes: HTMLElement[] } {
  const videos = context.library.videos;
  const query = context.query.trim().toLowerCase();
  if (query) {
    const found = videos
      .filter((video) =>
        [displayTitle(video), video.file_name, video.episode?.show ?? ""].some((text) => text.toLowerCase().includes(query)),
      )
      .sort(byTitle);
    return {
      title: "Search",
      nodes: found.length
        ? [section(`Results for “${context.query.trim()}”`, found.map((video) => card(context, video)))]
        : [empty("No matches", `Nothing in this library matches “${context.query.trim()}”.`)],
    };
  }
  if (!videos.length) {
    return {
      title: "Home",
      nodes: [empty("No videos yet", "Videos you add to Flick on that computer show up here.", link("Refresh", context.refresh))],
    };
  }
  const allShows = shows(videos);
  switch (context.view.view) {
    case "all":
      return { title: "All Videos", nodes: [section("All Videos", [...videos].sort(byTitle).map((video) => card(context, video)))] };
    case "shows":
      return {
        title: "Shows",
        nodes: allShows.size
          ? [section("Shows", [...allShows].map(([name, list]) => showCard(context, name, list)))]
          : [empty("No shows", "Files named like Show.S01E02.mkv are grouped into shows.")],
      };
    case "show": {
      const name = context.view.show;
      const episodes = allShows.get(name) ?? [];
      const seasons = new Map<number, Video[]>();
      for (const episode of episodes) {
        const season = episode.episode?.season ?? 0;
        seasons.set(season, [...(seasons.get(season) ?? []), episode]);
      }
      return {
        title: name,
        nodes: episodes.length
          ? [...seasons].map(([season, list]) => section(`Season ${season}`, list.map((video) => card(context, video, { episode: true }))))
          : [empty("Not found", "This show is no longer in the library.")],
      };
    }
    default: {
      const nodes: HTMLElement[] = [];
      const resume = continueWatching(videos);
      if (resume.length) nodes.push(section("Continue Watching", resume.slice(0, 6).map((video) => card(context, video)), { wide: true }));
      if (allShows.size) {
        nodes.push(
          section("Shows", [...allShows].slice(0, 8).map(([name, list]) => showCard(context, name, list)), {
            action: allShows.size > 8 ? link("See All", () => context.go({ view: "shows" })) : undefined,
          }),
        );
      }
      const films = videos.filter((video) => !video.episode).sort(byTitle);
      if (films.length) {
        nodes.push(
          section("Films", films.slice(0, 12).map((video) => card(context, video)), {
            action: films.length > 12 ? link("See All", () => context.go({ view: "all" })) : undefined,
          }),
        );
      }
      return { title: "Home", nodes };
    }
  }
}

/** Draws the library into `root`, keeping the search field's focus. */
export function renderLibrary(root: HTMLElement, context: LibraryContext): void {
  const { title, nodes } = content(context);
  const searchHadFocus = document.activeElement?.classList.contains("w-search-input") ?? false;

  const nav = h(
    "nav",
    { class: "w-nav", "aria-label": "Library" },
    ...NAV.map((item) => {
      const current =
        !context.query &&
        (context.view.view === item.view || (item.view === "shows" && context.view.view === "show"));
      const button = h("button", { type: "button", class: "w-nav-item", "aria-current": current ? "page" : undefined }, icon(item.icon), h("span", {}, item.label));
      button.addEventListener("click", () => {
        context.search("");
        context.go({ view: item.view } as View);
      });
      return button;
    }),
  );

  const signOut = h("button", { type: "button", class: "w-nav-item w-sign-out" }, icon("signOut"), h("span", {}, "Sign Out"));
  signOut.addEventListener("click", context.signOut);

  const sidebar = h(
    "aside",
    { class: "w-sidebar" },
    h("div", { class: "w-brand" }, h("img", { src: "/images/favicon.svg", alt: "", width: 26, height: 26 }), h("span", {}, "Flick")),
    h("p", { class: "w-nav-heading" }, "Library"),
    nav,
    h(
      "div",
      { class: "w-sidebar-foot" },
      h("div", { class: "w-server", title: context.server.address }, h("span", { class: "w-dot", "aria-hidden": "true" }), h("span", { class: "w-server-name" }, context.library.server_name)),
      signOut,
    ),
  );

  const input = h("input", {
    class: "w-search-input",
    type: "search",
    placeholder: "Search",
    "aria-label": "Search this library",
    value: context.query,
    autocomplete: "off",
    spellcheck: "false",
  });
  input.addEventListener("input", () => context.search(input.value));
  input.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && input.value) {
      event.preventDefault();
      context.search("");
    }
  });

  const back =
    context.view.view === "show" && !context.query
      ? (() => {
          const button = h("button", { type: "button", class: "w-icon-button", "aria-label": "Shows" }, icon("back"));
          button.addEventListener("click", () => context.go({ view: "shows" }));
          return button;
        })()
      : null;

  const header = h(
    "header",
    { class: "w-header" },
    h("div", { class: "w-title" }, back, h("h1", {}, title)),
    h("label", { class: "w-search" }, icon("search"), input, h("kbd", { class: "w-search-key", "aria-hidden": "true" }, "/")),
  );

  const main = h("main", { class: "w-main", id: "main" }, header, h("div", { class: "w-content" }, ...nodes));
  root.replaceChildren(h("div", { class: "w-shell" }, sidebar, main));
  if (searchHadFocus) {
    input.focus();
    input.setSelectionRange(input.value.length, input.value.length);
  }
}
