// YouTube URL helpers shared by the web app (document seek links) and
// the extension (capture dedupe/adapters). One implementation: the two
// previous copies had drifted (host sets, /watch exactness, 11-character
// id validation), so the same URL could resolve differently per app.

const YOUTUBE_HOSTS = new Set([
  "youtube.com",
  "www.youtube.com",
  "m.youtube.com",
  "music.youtube.com",
  "youtu.be",
  "www.youtu.be",
  "youtube-nocookie.com",
  "www.youtube-nocookie.com",
]);

function validVideoId(value: unknown): string | null {
  const id = String(value || "").trim();
  return /^[A-Za-z0-9_-]{11}$/.test(id) ? id : null;
}

/** True for any YouTube page, not just a video. */
export function isYouTubeUrl(raw: unknown): boolean {
  try {
    const url = new URL(String(raw || ""));
    return (
      (url.protocol === "http:" || url.protocol === "https:") &&
      YOUTUBE_HOSTS.has(url.hostname.toLowerCase())
    );
  } catch (_) {
    return false;
  }
}

/**
 * Extracts the 11-character video id from watch, shorts, live, embed and
 * youtu.be URLs. Returns null for YouTube home/search/channel pages and
 * non-YouTube hosts.
 */
export function youtubeVideoId(raw: unknown): string | null {
  let url: URL;
  try {
    url = new URL(String(raw || ""));
  } catch (_) {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;

  const host = url.hostname.toLowerCase();
  if (host === "youtu.be" || host === "www.youtu.be") {
    return validVideoId(url.pathname.split("/").filter(Boolean)[0]);
  }
  if (!isYouTubeUrl(url.href)) return null;

  if (url.pathname === "/watch") {
    return validVideoId(url.searchParams.get("v"));
  }
  const match = url.pathname.match(/^\/(shorts|live|embed)\/([A-Za-z0-9_-]{11})(?:[/?]|$)/);
  return match ? match[2] : null;
}

/**
 * Canonical watch URL, so youtube.com/watch, youtu.be and /shorts/ for
 * the same video dedupe to one document on the server.
 */
export function canonicalWatchUrl(videoId: string): string {
  return `https://www.youtube.com/watch?v=${encodeURIComponent(videoId)}`;
}
