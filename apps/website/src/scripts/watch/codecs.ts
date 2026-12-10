// Which videos this browser can play as they are. The listing names each
// file's codecs (FFmpeg's names); the browser is asked about the container
// with RFC 6381 codec strings. The same table is in crates/flick-cast's
// browser.rs, for the stream page.

import type { Quality, Video } from "./server";

const VIDEO_CODECS: Record<string, string> = {
  h264: "avc1.640028",
  hevc: "hvc1.1.6.L120.90",
  av1: "av01.0.08M.08",
  vp9: "vp09.00.40.08",
  vp8: "vp8",
  theora: "theora",
};

const AUDIO_CODECS: Record<string, string> = {
  aac: "mp4a.40.2",
  mp3: "mp4a.69",
  opus: "opus",
  vorbis: "vorbis",
  flac: "flac",
  ac3: "ac-3",
  eac3: "ec-3",
  alac: "alac",
};

/** Codecs no browser plays: these always go to a converted quality. */
const UNPLAYABLE = [
  /^mpeg[12]video$/,
  /^mpeg4$/,
  /^msmpeg4/,
  /^vc1$/,
  /^wmv/,
  /^h263/,
  /^prores$/,
  /^dvvideo$/,
  /^mjpeg$/,
  /^rv\d+$/,
  /^flv1$/,
  /^cinepak$/,
  /^indeo/,
  /^dts$/,
  /^truehd$/,
  /^mlp$/,
  /^mp[12]$/,
  /^wma/,
  /^cook$/,
  /^amr/,
  /^pcm_/,
];

/** The type to ask the browser about for a listing's MIME type. */
function container(mime: string): string {
  if (mime === "video/quicktime") return "video/mp4";
  return mime;
}

/**
 * `yes` when the browser says it plays the file, `no` when it cannot, and
 * `maybe` when the codecs are unknown: then try it, and fall back.
 */
export function canPlay(video: Video, probe: HTMLVideoElement): "yes" | "no" | "maybe" {
  const type = container(video.mime || "");
  if (!type || !probe.canPlayType(type)) return "no";
  const audio = video.audio_tracks[0]?.codec ?? null;
  const codecs = [video.video_codec ?? null, audio].filter((codec): codec is string => Boolean(codec));
  if (codecs.some((codec) => UNPLAYABLE.some((pattern) => pattern.test(codec)))) return "no";
  if (!video.video_codec || (video.audio_tracks.length > 0 && !audio)) return "maybe";
  const strings = codecs.map((codec) => VIDEO_CODECS[codec] ?? AUDIO_CODECS[codec]);
  if (strings.some((value) => !value)) return "maybe";
  return probe.canPlayType(`${type}; codecs="${strings.join(", ")}"`) ? "yes" : "no";
}

/** The converted quality to use when the original cannot play. */
export function defaultQuality(video: Video, qualities: Quality[]): Quality | null {
  const tiers: Quality[] = qualities.filter((quality) => quality !== "original");
  if (!tiers.length) return null;
  // A wide film is 1280 × 534 at 720p, so the width counts as much as
  // the height.
  const fits = (quality: Quality) => {
    const [width, height] = ({ "1080p-high": [1920, 1080], "1080p": [1920, 1080], "720p": [1280, 720], "480p": [854, 480], original: [0, 0] } as const)[quality];
    return !video.height || video.height >= height * 0.9 || video.width >= width * 0.9;
  };
  return (["1080p", "720p", "480p", "1080p-high"] as Quality[]).find((quality) => tiers.includes(quality) && fits(quality))
    ?? tiers[tiers.length - 1];
}

export const QUALITY_LABELS: Record<Quality, string> = {
  original: "Original",
  "1080p-high": "1080p High",
  "1080p": "1080p",
  "720p": "720p",
  "480p": "480p",
};

/** `4K`, `1080p`, `720p`, or `SD`, from the picture's height. */
export function resolutionBadge(video: Video): string | null {
  const { width, height } = video;
  if (!height) return null;
  if (height >= 1600 || width >= 3200) return "4K";
  if (height >= 1000 || width >= 1800) return "1080p";
  if (height >= 700 || width >= 1200) return "720p";
  return "SD";
}
