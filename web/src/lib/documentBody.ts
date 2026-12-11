// Turns a captured body's plain text into something readable.
//
// Captures are stored as flattened text: one line per text node, with blank
// lines between them. On their own they read as an undifferentiated wall, so
// this groups them into paragraphs, promotes standalone short lines to
// headings, and reformats video chapter lists and transcripts. YouTube time
// marks become links that seek to that second in the video.

import { m } from "./paraglide/messages.js";

export interface Segment {
  text: string;
  href?: string;
}

export interface BodyRow {
  /// The timecode as written, e.g. "03:54" or "1:02:33".
  label: string;
  href?: string;
  segments: Segment[];
}

/// A block of consecutive transcript captions, split by pauses and length.
export interface TranscriptParagraph {
  captions: BodyRow[];
}

export type BodyBlock =
  | { kind: "heading"; text: string }
  | { kind: "paragraph"; segments: Segment[] }
  | { kind: "chapters"; lead?: Segment[]; rows: BodyRow[] }
  | { kind: "transcript"; paragraphs: TranscriptParagraph[] };

const TIMECODE = String.raw`\d{1,2}:\d{2}(?::\d{2})?`;
const BRACKETED_TIMECODE = new RegExp(String.raw`\[(${TIMECODE})\]`, "g");
const BARE_TIMECODE = new RegExp(String.raw`\b${TIMECODE}\b`, "g");
const URL_PATTERN = /https?:\/\/[^\s<>()]+/g;
const TRAILING_PUNCTUATION = /[.,;:!?'"]$/;

/// Split transcripts into paragraphs of roughly a minute or this many
/// characters, whichever comes first. Timestamps only give start times, so
/// gaps between them don't reliably mean a pause.
const TRANSCRIPT_MAX_CHARS = 500;
const TRANSCRIPT_PARAGRAPH_SECONDS = 60;

/// The YouTube video id, or null for other URLs and non-YouTube hosts.
export function youtubeVideoId(url: string | null | undefined): string | null {
  if (!url) return null;
  try {
    const parsed = new URL(url);
    const host = parsed.hostname.replace(/^(www|m|music)\./, "");
    if (host === "youtu.be") {
      return parsed.pathname.split("/").filter(Boolean)[0] ?? null;
    }
    if (host === "youtube.com") {
      const id = parsed.searchParams.get("v");
      if (id) return id;
      const path = parsed.pathname.match(/^\/(?:shorts|embed|live)\/([^/?#]+)/);
      if (path) return path[1];
    }
  } catch {
    return null;
  }
  return null;
}

function secondsOf(timecode: string): number | null {
  const parts = timecode.split(":").map(Number);
  if (parts.some((part) => !Number.isFinite(part))) return null;
  if (parts.length === 2) return parts[0] * 60 + parts[1];
  if (parts.length === 3) return parts[0] * 3600 + parts[1] * 60 + parts[2];
  return null;
}

function seekHref(videoId: string, timecode: string): string | undefined {
  const seconds = secondsOf(timecode);
  if (seconds === null) return undefined;
  return `https://www.youtube.com/watch?v=${encodeURIComponent(videoId)}&t=${seconds}s`;
}

function pushText(segments: Segment[], text: string): void {
  if (!text) return;
  const last = segments.at(-1);
  if (last && last.href === undefined) last.text += text;
  else segments.push({ text });
}

/// Splits text into plain runs and links: URLs always, and timecodes when the
/// document is a YouTube video.
function tokenize(text: string, videoId: string | null): Segment[] {
  const segments: Segment[] = [];
  const pattern = videoId
    ? new RegExp(String.raw`https?://[^\s<>()]+|\[${TIMECODE}\]`, "gi")
    : new RegExp(URL_PATTERN.source, "g");
  let last = 0;

  for (const match of text.matchAll(pattern)) {
    const start = match.index ?? 0;
    const raw = match[0];
    if (start > last) pushText(segments, text.slice(last, start));

    if (raw.startsWith("http")) {
      let url = raw;
      let trailing = "";
      while (TRAILING_PUNCTUATION.test(url)) {
        trailing = url.slice(-1) + trailing;
        url = url.slice(0, -1);
      }
      segments.push({ text: url, href: url });
      pushText(segments, trailing);
    } else if (videoId) {
      const timecode = raw.replace(/^\[|\]$/g, "");
      const href = seekHref(videoId, timecode);
      if (href) segments.push({ text: raw, href });
      else pushText(segments, raw);
    } else {
      pushText(segments, raw);
    }
    last = start + raw.length;
  }

  if (last < text.length) pushText(segments, text.slice(last));
  return segments;
}

function count(paragraph: string, pattern: RegExp): number {
  return [...paragraph.matchAll(new RegExp(pattern.source, "g"))].length;
}

const TRANSCRIPT_LABEL = /^(transcript|transcription)\s*:/i;
const CHAPTERS_LABEL = /^(chapters|таймкоды|timestamps|timecodes)\s*:/i;

function isTranscript(paragraph: string): boolean {
  // A transcript label is proof enough, even for a short one; without a label,
  // require several markers so ordinary prose with a time doesn't qualify.
  return count(paragraph, BRACKETED_TIMECODE) >= (TRANSCRIPT_LABEL.test(paragraph) ? 1 : 3);
}

function isChapterList(paragraph: string): boolean {
  return count(paragraph, BARE_TIMECODE) >= (CHAPTERS_LABEL.test(paragraph) ? 1 : 3);
}

/// A standalone short line without closing punctuation, used as a section
/// heading by the pages these captures come from.
function isHeading(text: string): boolean {
  if (text.includes("\n")) return false;
  const trimmed = text.trim();
  if (trimmed.length === 0 || trimmed.length > 72) return false;
  if (trimmed.split(/\s+/).length > 10) return false;
  if (/[.!?…,;:]$/.test(trimmed)) return false;
  if (
    /^(channel|description|duration|published|language|transcript|transcription|chapters|таймкоды)\s*:/i.test(
      trimmed,
    )
  ) {
    return false;
  }
  if (trimmed.includes("|") || trimmed.includes("://") || trimmed.includes("·")) return false;
  // Section headings start with a capital; this keeps counters like "0 stars"
  // and other short data lines from being promoted.
  if (!/^\p{Lu}/u.test(trimmed)) return false;
  return /\p{L}/u.test(trimmed);
}

function chaptersFrom(paragraph: string, videoId: string | null): BodyBlock {
  const matches = [...paragraph.matchAll(new RegExp(BARE_TIMECODE.source, "g"))];
  const first = matches[0];
  const lead = paragraph.slice(0, first.index ?? 0).trim();
  const rows: BodyRow[] = matches.map((match, index) => {
    const start = (match.index ?? 0) + match[0].length;
    const end =
      index + 1 < matches.length
        ? (matches[index + 1].index ?? paragraph.length)
        : paragraph.length;
    return {
      label: match[0],
      href: videoId ? seekHref(videoId, match[0]) : undefined,
      segments: tokenize(paragraph.slice(start, end).trim(), videoId),
    };
  });
  return { kind: "chapters", lead: lead ? tokenize(lead, videoId) : undefined, rows };
}

function transcriptFrom(paragraph: string, videoId: string | null): BodyBlock {
  const matches = [...paragraph.matchAll(new RegExp(BRACKETED_TIMECODE.source, "g"))];
  const rows: BodyRow[] = matches.map((match, index) => {
    const start = (match.index ?? 0) + match[0].length;
    const end =
      index + 1 < matches.length
        ? (matches[index + 1].index ?? paragraph.length)
        : paragraph.length;
    // The captions are joined into one paragraph, so each keeps its trailing
    // space; otherwise adjacent captions would collide.
    const segments = tokenize(paragraph.slice(start, end).trim(), videoId);
    pushText(segments, " ");
    return {
      label: match[1],
      href: videoId ? seekHref(videoId, match[1]) : undefined,
      segments,
    };
  });

  // Captions run together with no blank lines, so the timestamps are the only
  // natural place to break them: paragraphs start on a time boundary once one
  // reaches a readable size or duration.
  const paragraphs: TranscriptParagraph[] = [];
  let captions: BodyRow[] = [];
  let chars = 0;
  let start = 0;

  for (const row of rows) {
    const seconds = secondsOf(row.label);
    if (captions.length === 0) {
      if (seconds !== null) start = seconds;
    } else if (
      chars >= TRANSCRIPT_MAX_CHARS ||
      (seconds !== null && seconds - start >= TRANSCRIPT_PARAGRAPH_SECONDS)
    ) {
      paragraphs.push({ captions });
      captions = [];
      chars = 0;
      if (seconds !== null) start = seconds;
    }
    captions.push(row);
    chars += row.segments.reduce((total, segment) => total + segment.text.length, 0);
  }
  if (captions.length > 0) paragraphs.push({ captions });

  return { kind: "transcript", paragraphs };
}

export function parseDocumentBody(
  body: string,
  url: string | null,
  sourceType: string,
): BodyBlock[] {
  const videoId = sourceType === "video" ? youtubeVideoId(url) : null;
  const paragraphs = body
    .replace(/\r\n?/g, "\n")
    .split(/\n\s*\n+/)
    .map((paragraph) => paragraph.trim())
    .filter(Boolean);

  const blocks: BodyBlock[] = [];
  // A body of one or two lines is a note, not a page: don't promote anything.
  const allowHeadings = paragraphs.length >= 3;

  for (const raw of paragraphs) {
    const text = raw
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean)
      .join(" ");

    if (sourceType === "video" && isTranscript(text)) {
      if (TRANSCRIPT_LABEL.test(text)) {
        blocks.push({ kind: "heading", text: m.document_transcript_heading() });
      }
      blocks.push(transcriptFrom(text.replace(TRANSCRIPT_LABEL, "").trimStart(), videoId));
      continue;
    }

    if (sourceType === "video" && isChapterList(text)) {
      blocks.push(chaptersFrom(text, videoId));
      continue;
    }

    if (allowHeadings && isHeading(text)) {
      blocks.push({ kind: "heading", text });
    } else {
      blocks.push({ kind: "paragraph", segments: tokenize(text, videoId) });
    }
  }

  return blocks;
}
