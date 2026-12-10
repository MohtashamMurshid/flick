// Talks to a Flick library server from the browser: the remote library
// protocol in crates/flick-remote, over HTTPS at the machine's Tailscale
// name. The video never passes through flick.mohtasham.dev.

export const DEFAULT_PORT = 47117;

export interface Hello {
  protocol: number;
  server_name: string;
  pairing_open: boolean;
  web?: string | null;
}

export interface Progress {
  position: number;
  duration: number;
  finished: boolean;
  updated: number;
  revision?: number;
}

export interface AudioTrack {
  track: number;
  language: string | null;
  title: string | null;
  channels: number;
  codec?: string | null;
}

export interface SubtitleFile {
  index: number;
  file_name: string;
  language: string | null;
}

export interface EmbeddedSubtitle {
  track: number;
  language: string | null;
  title: string | null;
  text: boolean;
}

export interface Episode {
  show: string;
  season: number;
  number: number;
}

export interface Video {
  id: string;
  title: string;
  file_name: string;
  size: number;
  duration: number;
  width: number;
  height: number;
  mime: string;
  video_codec?: string | null;
  episode: Episode | null;
  complete: boolean;
  progress: number;
  poster: boolean;
  subtitles: SubtitleFile[];
  embedded_subtitles: EmbeddedSubtitle[];
  audio_tracks: AudioTrack[];
  resume: Progress | null;
}

export type Quality = "original" | "1080p-high" | "1080p" | "720p" | "480p";

export interface Library {
  protocol: number;
  server_name: string;
  qualities: Quality[];
  capabilities: string[];
  videos: Video[];
}

/** A failed request. `status` is 0 when the server could not be reached. */
export class ServerError extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

/**
 * `mac-mini.tail1234.ts.net:47117` from what someone typed or pasted: a
 * name, a name and port, an https:// address, or a watch link. Null when it
 * is not a Tailscale name.
 */
export function parseAddress(text: string): string | null {
  let value = text.trim();
  const fragment = value.indexOf("#server=");
  if (fragment !== -1) value = value.slice(fragment + "#server=".length);
  value = value.replace(/^[a-z]+:\/\//i, "").split(/[/?#]/)[0].toLowerCase();
  const match = /^([a-z0-9-]+(?:\.[a-z0-9-]+)+)(?::(\d{1,5}))?$/.exec(value);
  if (!match) return null;
  const [, host, port] = match;
  if (/^\d+(\.\d+){3}$/.test(host)) return null;
  const number = port ? Number(port) : DEFAULT_PORT;
  if (number < 1 || number > 65535) return null;
  return `${host}:${number}`;
}

/** The six digits Flick shows, from what someone typed. */
export function parseCode(text: string): string | null {
  const digits = text.replace(/\D/g, "");
  return digits.length === 6 ? digits : null;
}

async function request(url: string, init: RequestInit = {}): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(url, { cache: "no-store", ...init });
  } catch {
    throw new ServerError("unreachable", 0);
  }
  if (!response.ok) {
    let message = `${response.status} ${response.statusText}`;
    try {
      const body = (await response.json()) as { message?: string };
      if (body.message) message = body.message;
    } catch {
      // Not JSON; the status says enough.
    }
    throw new ServerError(message, response.status);
  }
  return response;
}

/** The token from a pairing string, `flick-remote://<host>:<port>/#<token>`. */
function tokenFromPairing(pairing: string): string {
  const token = pairing.split("#")[1] ?? "";
  if (!/^[0-9a-f]{64}$/.test(token)) throw new ServerError("The server sent a pairing string without a token", 500);
  return token;
}

/** Renew a ticket this long before it runs out. */
const TICKET_MARGIN_MS = 30 * 60 * 1000;

export class Server {
  private ticketValue: { ticket: string; until: number } | null = null;

  constructor(
    readonly address: string,
    readonly token: string,
  ) {}

  get origin(): string {
    return `https://${this.address}`;
  }

  static async hello(address: string): Promise<Hello> {
    const response = await request(`https://${address}/v1/hello`);
    return (await response.json()) as Hello;
  }

  /** Trades the six-digit code Flick shows for the pairing token. */
  static async pair(address: string, code: string): Promise<string> {
    const response = await request(`https://${address}/v1/pair`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ code }),
    });
    const { pairing } = (await response.json()) as { pairing: string };
    return tokenFromPairing(pairing);
  }

  private headers(): HeadersInit {
    return { authorization: `Bearer ${this.token}` };
  }

  async library(): Promise<Library> {
    const response = await request(`${this.origin}/v1/library`, { headers: this.headers() });
    return (await response.json()) as Library;
  }

  /** A watch ticket, renewed well before it expires. */
  async ticket(): Promise<string> {
    if (this.ticketValue && this.ticketValue.until - Date.now() > TICKET_MARGIN_MS) {
      return this.ticketValue.ticket;
    }
    const response = await request(`${this.origin}/v1/watch`, { method: "POST", headers: this.headers() });
    const { ticket, expires_in } = (await response.json()) as { ticket: string; expires_in: number };
    this.ticketValue = { ticket, until: Date.now() + expires_in * 1000 };
    return ticket;
  }

  private base(ticket: string): string {
    return `${this.origin}/v1/w/${ticket}`;
  }

  media(ticket: string, id: string): string {
    return `${this.base(ticket)}/media/${id}`;
  }

  hls(ticket: string, id: string, quality: Quality, audio?: number): string {
    const query = audio ? `?audio=${audio}` : "";
    return `${this.base(ticket)}/hls/${id}/${quality}/index.m3u8${query}`;
  }

  poster(ticket: string, id: string): string {
    return `${this.base(ticket)}/poster/${id}`;
  }

  sidecarSubtitle(ticket: string, id: string, index: number): string {
    return `${this.base(ticket)}/subtitles/${id}/${index}`;
  }

  embeddedSubtitle(ticket: string, id: string, track: number): string {
    return `${this.base(ticket)}/subtitles/${id}/embedded/${track}`;
  }

  /** Saves where playback is; `keepalive` lets it finish as the page closes. */
  async saveProgress(id: string, progress: Omit<Progress, "updated" | "revision">, keepalive = false): Promise<void> {
    await request(`${this.origin}/v1/progress/${id}`, {
      method: "PUT",
      headers: { ...this.headers(), "content-type": "application/json" },
      body: JSON.stringify({ ...progress, updated: Math.floor(Date.now() / 1000) }),
      keepalive,
    });
  }
}

/** The paired server this browser remembers. */
export interface Saved {
  address: string;
  token: string;
  name: string;
}

const STORAGE_KEY = "flick-watch";

export function loadSaved(): Saved | null {
  try {
    const value = JSON.parse(localStorage.getItem(STORAGE_KEY) || "null") as Saved | null;
    if (value && typeof value.address === "string" && typeof value.token === "string") return value;
  } catch {
    // Storage can be unavailable or hold something else.
  }
  return null;
}

export function save(saved: Saved | null): void {
  try {
    if (saved) localStorage.setItem(STORAGE_KEY, JSON.stringify(saved));
    else localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Without storage, the next visit asks for a code again.
  }
}
