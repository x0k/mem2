// YouTube URLs and document formatting.
//
// The page-side extractor in adapters/youtube.ts returns metadata plus caption
// segments; this module turns that into the same text payload the generic page
// reader sends. Keeping it here makes the formatting testable without a browser.

export interface TranscriptSegment {
  text: string;
  startMs: number;
}

export interface YouTubeDocumentInfo {
  videoId: string;
  title?: string;
  channel?: string;
  description?: string;
  durationSeconds?: number;
  published?: string;
  language?: string;
  automatic?: boolean;
  segments?: TranscriptSegment[];
  error?: string;
}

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

/// True for any YouTube page, not just a video.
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

/// Extracts the 11-character video id from watch, shorts, live, embed and
/// youtu.be URLs. Returns null for YouTube home/search/channel pages.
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
  const match = url.pathname.match(
    /^\/(shorts|live|embed)\/([A-Za-z0-9_-]{11})(?:[/?]|$)/,
  );
  return match ? match[2] : null;
}

/// Canonical watch URL, so youtube.com/watch, youtu.be and /shorts/ for the same
/// video dedupe to one document on the server.
export function canonicalWatchUrl(videoId: string): string {
  return `https://www.youtube.com/watch?v=${encodeURIComponent(videoId)}`;
}

export function formatDuration(totalSeconds: unknown): string {
  const seconds = Math.max(0, Math.round(Number(totalSeconds) || 0));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = seconds % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
  }
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

export function formatTimestamp(totalSeconds: unknown): string {
  const seconds = Math.max(0, Math.floor(Number(totalSeconds) || 0));
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  const rest = seconds % 60;
  if (hours > 0) {
    return `${hours}:${String(minutes).padStart(2, "0")}:${String(rest).padStart(2, "0")}`;
  }
  return `${minutes}:${String(rest).padStart(2, "0")}`;
}

function cleanSegment(text: unknown): string {
  return String(text || "")
    .replace(/\s+/g, " ")
    .trim();
}

/// Groups caption events into readable lines, roughly every 30 seconds or 280
/// characters, each prefixed with its start time.
export function transcriptLines(
  segments: TranscriptSegment[] | null | undefined,
  gapSeconds = 30,
  maxChars = 280,
): string[] {
  const lines: string[] = [];
  let current: { startMs: number; parts: string[] } | null = null;

  const flush = (): void => {
    if (current && current.parts.length) {
      lines.push(
        `[${formatTimestamp(current.startMs / 1000)}] ${current.parts.join(" ")}`,
      );
    }
    current = null;
  };

  for (const segment of Array.isArray(segments) ? segments : []) {
    const text = cleanSegment(segment.text);
    if (!text) continue;
    const startMs = Math.max(0, Number(segment.startMs) || 0);
    if (!current) {
      current = { startMs, parts: [text] };
      continue;
    }
    const length = current.parts.join(" ").length;
    const gap = (startMs - current.startMs) / 1000;
    if (gap >= gapSeconds || length + text.length + 1 > maxChars) {
      flush();
      current = { startMs, parts: [text] };
    } else {
      current.parts.push(text);
    }
  }
  flush();
  return lines;
}

/// Builds the document body: channel and duration first (so they are searchable),
/// then the description and timestamped transcript.
export function buildYouTubeDocument(info: YouTubeDocumentInfo): {
  title: string;
  url: string;
  body: string;
} {
  const lines: string[] = [];
  const title = String(info.title || "").trim() || "YouTube video";
  const channel = String(info.channel || "").trim();
  if (channel) lines.push(`Channel: ${channel}`);

  const meta: string[] = [];
  if (info.durationSeconds) {
    meta.push(`Duration: ${formatDuration(info.durationSeconds)}`);
  }
  if (info.published) {
    meta.push(`Published: ${String(info.published).slice(0, 10)}`);
  }
  if (info.language) {
    meta.push(
      `Language: ${info.language}${info.automatic ? " (auto-generated)" : ""}`,
    );
  }
  if (meta.length) lines.push(meta.join(" · "));

  const description = String(info.description || "").trim();
  if (description) {
    lines.push("", "Description:", description);
  }

  const segments = Array.isArray(info.segments) ? info.segments : [];
  if (segments.length) {
    lines.push("", "Transcript:");
    lines.push(...transcriptLines(segments));
  } else {
    const reason = String(info.error || "")
      .trim()
      .replace(/\.$/, "");
    lines.push(
      "",
      reason ? `Transcript: unavailable — ${reason}.` : "Transcript: unavailable.",
    );
  }

  return {
    title,
    url: canonicalWatchUrl(info.videoId),
    body: lines.join("\n").trim(),
  };
}
