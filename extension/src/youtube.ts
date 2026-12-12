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

// URL helpers live in mem2-ui (shared with the web app's seek links);
// re-exported here so existing extension imports keep working.
import { canonicalWatchUrl } from "mem2-ui/youtube.js";

export { canonicalWatchUrl, isYouTubeUrl, youtubeVideoId } from "mem2-ui/youtube.js";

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
      lines.push(`[${formatTimestamp(current.startMs / 1000)}] ${current.parts.join(" ")}`);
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
    meta.push(`Language: ${info.language}${info.automatic ? " (auto-generated)" : ""}`);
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
    lines.push("", reason ? `Transcript: unavailable — ${reason}.` : "Transcript: unavailable.");
  }

  return {
    title,
    url: canonicalWatchUrl(info.videoId),
    body: lines.join("\n").trim(),
  };
}
