// YouTube adapter.
//
// The page-side extractor runs in the MAIN world because the player response,
// caption tracks and `ytcfg` are page globals. The worker only sees the
// normalised document, so the rest of the capture pipeline has no YouTube branches.

import { buildYouTubeDocument, transcriptLines, youtubeVideoId } from "../youtube";
import type { TranscriptSegment } from "../youtube";
import type { Adapter } from "./types";

interface CaptionTrack {
  languageCode?: string;
  kind?: string;
  baseUrl?: string;
}

export interface YouTubeExtraction {
  videoId: string;
  title: string;
  channel: string;
  description: string;
  durationSeconds: number;
  published: string;
  language: string;
  automatic: boolean;
  segments: TranscriptSegment[];
  error: string;
}

/// Runs in the page's MAIN world on a YouTube video page. It reads the current
/// player response, picks a caption track (the browser language first, manual
/// before auto-generated), and downloads the transcript with the page's own
/// session. Nothing here imports from the worker: executeScript serialises it.
export async function extractYouTube(delayMs: number): Promise<YouTubeExtraction | null> {
  const sleep = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));
  if (delayMs > 0) {
    await sleep(delayMs);
  }

  const locationVideoId = (): string => {
    try {
      const url = new URL(location.href);
      const host = url.hostname.toLowerCase();
      if (host === "youtu.be" || host === "www.youtu.be") {
        return url.pathname.split("/").filter(Boolean)[0] || "";
      }
      if (!/(^|\.)youtube\.com$/.test(host) && !/(^|\.)youtube-nocookie\.com$/.test(host)) {
        return "";
      }
      if (url.pathname === "/watch") {
        return url.searchParams.get("v") || "";
      }
      const match = url.pathname.match(/^\/(shorts|live|embed)\/([A-Za-z0-9_-]{11})/);
      return match ? match[2] : "";
    } catch (_) {
      return "";
    }
  };

  const videoId = locationVideoId();
  if (!/^[A-Za-z0-9_-]{11}$/.test(videoId)) return null;

  const meta = (name: string): string => {
    const el = document.querySelector(`meta[property="${name}"], meta[name="${name}"]`);
    return el ? String((el as HTMLMetaElement).content || "").trim() : "";
  };

  const firstText = (selectors: string[]): string => {
    for (const selector of selectors) {
      const text = String(document.querySelector(selector)?.textContent || "").trim();
      if (text) return text;
    }
    return "";
  };

  // The player element holds the current response even after SPA navigation;
  // ytInitialPlayerResponse is only the initial page load.
  const findPlayerResponse = async (): Promise<any> => {
    for (let attempt = 0; attempt < 12; attempt += 1) {
      const player = document.querySelector<HTMLElement>("#movie_player");
      if (player && typeof player.getPlayerResponse === "function") {
        try {
          const response = player.getPlayerResponse();
          if (response?.videoDetails?.videoId === videoId) return response;
        } catch (_) {
          // The player may still be initialising.
        }
      }
      const win = window as any;
      if (win.ytInitialPlayerResponse?.videoDetails?.videoId === videoId) {
        return win.ytInitialPlayerResponse;
      }
      await sleep(250);
    }
    return null;
  };

  const parseAfterMarker = (
    html: string,
    marker: string,
    accept: ((parsed: any) => boolean) | null,
  ): any => {
    let index = html.indexOf(marker);
    while (index !== -1) {
      const brace = html.indexOf("{", index + marker.length);
      if (brace !== -1) {
        let depth = 0;
        let inString = false;
        let escaped = false;
        let end = -1;
        for (let i = brace; i < html.length; i += 1) {
          const ch = html[i];
          if (inString) {
            if (escaped) escaped = false;
            else if (ch === "\\") escaped = true;
            else if (ch === '"') inString = false;
          } else if (ch === '"') {
            inString = true;
          } else if (ch === "{") {
            depth += 1;
          } else if (ch === "}") {
            depth -= 1;
            if (depth === 0) {
              end = i;
              break;
            }
          }
        }
        if (end !== -1) {
          try {
            const parsed = JSON.parse(html.slice(brace, end + 1));
            if (!accept || accept(parsed)) return parsed;
          } catch (_) {
            // Not the JSON object we wanted.
          }
        }
      }
      index = html.indexOf(marker, index + marker.length);
    }
    return null;
  };

  const parseInitialResponse = (html: string): any =>
    parseAfterMarker(
      html,
      "ytInitialPlayerResponse",
      (parsed) => parsed?.videoDetails?.videoId === videoId,
    );

  let pageHtml = "";
  const loadPageHtml = async (): Promise<string> => {
    if (pageHtml) return pageHtml;
    try {
      pageHtml = await fetch(`https://www.youtube.com/watch?v=${encodeURIComponent(videoId)}`, {
        credentials: "include",
      }).then((response) => response.text());
    } catch (_) {
      pageHtml = "";
    }
    return pageHtml;
  };

  let player = await findPlayerResponse();
  if (!player) {
    const html = await loadPageHtml();
    if (html) player = parseInitialResponse(html);
  }

  const details = player?.videoDetails || {};
  const micro = player?.microformat?.playerMicroformatRenderer || {};
  const tracks: CaptionTrack[] =
    player?.captions?.playerCaptionsTracklistRenderer?.captionTracks || [];

  const language = String(navigator.language || "en").toLowerCase();
  const baseLanguage = language.split("-")[0];
  const trackScore = (track: CaptionTrack): number => {
    const code = String(track.languageCode || "").toLowerCase();
    const languageScore = code === language ? 0 : code.split("-")[0] === baseLanguage ? 1 : 2;
    const kindScore = track.kind === "asr" ? 1 : 0;
    return languageScore * 10 + kindScore;
  };
  const track = tracks.length
    ? tracks.slice().sort((a, b) => trackScore(a) - trackScore(b))[0]
    : null;

  const parseJson3 = (payload: any): TranscriptSegment[] => {
    const events = Array.isArray(payload?.events) ? payload.events : [];
    const result: TranscriptSegment[] = [];
    for (const event of events) {
      if (!Array.isArray(event.segs)) continue;
      const text = event.segs
        .map((seg: any) => seg.utf8 || "")
        .join("")
        .replace(/\s+/g, " ")
        .trim();
      if (!text) continue;
      result.push({
        startMs: Math.max(0, Number(event.tStartMs) || 0),
        text,
      });
    }
    return result;
  };

  const decodeEntities = (text: string): string => {
    const textarea = document.createElement("textarea");
    textarea.innerHTML = text;
    return textarea.value;
  };

  const parseXml = (text: string): TranscriptSegment[] => {
    const doc = new DOMParser().parseFromString(text, "text/xml");
    const result: TranscriptSegment[] = [];
    for (const node of Array.from(doc.querySelectorAll("text"))) {
      const value = String(node.textContent || "")
        .replace(/\s+/g, " ")
        .trim();
      if (!value) continue;
      result.push({
        startMs: Math.max(0, (Number(node.getAttribute("start")) || 0) * 1000),
        text: value,
      });
    }
    return result;
  };

  const parseVtt = (text: string): TranscriptSegment[] => {
    const result: TranscriptSegment[] = [];
    const blocks = String(text)
      .replace(/\r\n?/g, "\n")
      .split(/\n{2,}/);
    for (const block of blocks) {
      const lines = block.split("\n").filter(Boolean);
      const timeIndex = lines.findIndex((line) => line.includes("-->"));
      if (timeIndex === -1) continue;
      const match = lines[timeIndex].match(/(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})/);
      if (!match) continue;
      const start =
        Number(match[1] || 0) * 3600 +
        Number(match[2]) * 60 +
        Number(match[3]) +
        Number(match[4]) / 1000;
      const value = lines
        .slice(timeIndex + 1)
        .join(" ")
        .replace(/<[^>]+>/g, " ")
        .replace(/\s+/g, " ")
        .trim();
      if (value) {
        result.push({
          startMs: Math.round(start * 1000),
          text: decodeEntities(value),
        });
      }
    }
    return result;
  };

  const parseTimestamp = (value: unknown): number => {
    const parts = String(value || "")
      .split(":")
      .map(Number);
    if (!parts.length || parts.some((part) => !Number.isFinite(part))) return 0;
    return parts.reduce((total, part) => total * 60 + part, 0) * 1000;
  };

  // Modern YouTube renders the transcript through a get_panel request. The
  // endpoint appears either as a show-panel command or as the content source of
  // an update-panel command; both carry the params get_panel needs.
  const findPanelEndpoint = (root: any): { panelId: string; params: string } | null => {
    const stack: any[] = [root];
    let guard = 0;
    while (stack.length && guard < 200_000) {
      guard += 1;
      const node = stack.pop();
      if (!node || typeof node !== "object") continue;
      const params = node.globalConfiguration?.params;
      const panelId =
        node.identifier?.tag === "PAmodern_transcript_view"
          ? node.identifier.tag
          : node.contentSourcePanelIdentifier?.tag === "PAmodern_transcript_view"
            ? node.contentSourcePanelIdentifier.tag
            : "";
      if (params && panelId) return { panelId, params };
      for (const value of Object.values(node)) {
        if (value && typeof value === "object") stack.push(value);
      }
    }
    return null;
  };

  const fetchPanelSegments = async (): Promise<TranscriptSegment[]> => {
    const config = (window as any).ytcfg;
    const context = config?.get?.("INNERTUBE_CONTEXT") || config?.data_?.INNERTUBE_CONTEXT;
    if (!context) return [];

    const request = async (root: any): Promise<{ found: TranscriptSegment[]; retry: boolean }> => {
      const endpoint = findPanelEndpoint(root);
      if (!endpoint) return { found: [], retry: true };

      try {
        const response = await fetch("/youtubei/v1/get_panel?prettyPrint=false", {
          method: "POST",
          credentials: "include",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            context,
            panelId: endpoint.panelId,
            params: endpoint.params,
          }),
        });
        if (!response.ok) return { found: [], retry: true };
        const data = await response.json();

        const found: TranscriptSegment[] = [];
        const panelVideoIds = new Set<string>();
        const stack: any[] = [data];
        while (stack.length) {
          const node = stack.pop();
          if (!node || typeof node !== "object") continue;

          if (typeof node.watchEndpoint?.videoId === "string") {
            panelVideoIds.add(node.watchEndpoint.videoId);
          }
          if (node.transcriptSegmentViewModel) {
            const view = node.transcriptSegmentViewModel;
            const text = String(view.simpleText || view.text?.simpleText || "")
              .replace(/\s+/g, " ")
              .trim();
            if (text) {
              found.push({ startMs: parseTimestamp(view.timestamp), text });
            }
            continue;
          }
          for (const value of Object.values(node)) {
            if (value && typeof value === "object") stack.push(value);
          }
        }

        // A panel from the previous SPA route belongs to another video.
        if (panelVideoIds.size && !panelVideoIds.has(videoId)) {
          return { found: [], retry: true };
        }
        found.sort((a, b) => a.startMs - b.startMs);
        return { found, retry: false };
      } catch (_) {
        return { found: [], retry: true };
      }
    };

    let result = await request((window as any).ytInitialData);
    if (!result.found.length && result.retry) {
      // On SPA navigation ytInitialData can still describe the previous video.
      // Fetch the watch page once and use its embedded data instead.
      const html = await loadPageHtml();
      if (html) {
        const fresh = parseAfterMarker(html, "ytInitialData", null);
        if (fresh) result = await request(fresh);
      }
    }
    return result.found;
  };

  let segments = await fetchPanelSegments();
  let transcriptError = "";
  if (!segments.length && track && track.baseUrl) {
    try {
      const jsonUrl = new URL(track.baseUrl, location.origin);
      jsonUrl.searchParams.set("fmt", "json3");
      const response = await fetch(jsonUrl.href, { credentials: "include" });
      const text = await response.text();
      if (response.ok && text.trim()) {
        try {
          segments = parseJson3(JSON.parse(text));
        } catch (_) {
          segments = [];
        }
        if (!segments.length) segments = parseXml(text);
      }
    } catch (_) {
      // Try the other formats below.
    }

    if (!segments.length) {
      try {
        const xmlUrl = new URL(track.baseUrl, location.origin);
        const response = await fetch(xmlUrl.href, { credentials: "include" });
        const text = await response.text();
        if (response.ok && text.trim()) segments = parseXml(text);
      } catch (_) {
        // Try VTT below.
      }
    }

    if (!segments.length) {
      try {
        const vttUrl = new URL(track.baseUrl, location.origin);
        vttUrl.searchParams.set("fmt", "vtt");
        const response = await fetch(vttUrl.href, { credentials: "include" });
        const text = await response.text();
        if (response.ok && text.trim()) segments = parseVtt(text);
      } catch (_) {
        // Report the empty transcript below.
      }
    }

    if (!segments.length) {
      transcriptError = "the caption track returned no text";
    }
  } else if (!segments.length) {
    transcriptError = player
      ? "no caption track is available"
      : "the video player was not readable";
  }

  // Keep the executeScript result bounded; the body is capped again later.
  let total = 0;
  const capped: TranscriptSegment[] = [];
  for (const segment of segments) {
    total += segment.text.length;
    if (total > 700_000) break;
    capped.push(segment);
  }

  const title = String(
    details.title || meta("og:title") || document.title.replace(/\s*-\s*YouTube\s*$/, ""),
  ).trim();
  const channel = String(
    details.author ||
      firstText([
        "ytd-watch-metadata #owner #channel-name a",
        "#owner #channel-name a",
        "ytd-channel-name a",
      ]),
  ).trim();
  const description = String(
    details.shortDescription ||
      meta("og:description") ||
      firstText(["#description-inline-expander", "#description"]),
  ).trim();
  const durationSeconds = Math.max(0, Number(details.lengthSeconds) || 0);
  const published = String(micro.publishDate || micro.uploadDate || "").trim();

  return {
    videoId,
    title,
    channel,
    description,
    durationSeconds,
    published,
    language: track ? String(track.languageCode || "") : "",
    automatic: Boolean(track && track.kind === "asr"),
    segments: capped,
    error: transcriptError,
  };
}

export const youtubeAdapter: Adapter<YouTubeExtraction | null> = {
  id: "youtube",
  trusted: true,
  sourceType: "video",
  matches: (url) => Boolean(youtubeVideoId(url)),
  func: extractYouTube,
  args: (delayMs) => [delayMs || 0],
  world: "MAIN",
  format(info) {
    if (!info || !info.videoId) {
      throw new Error("Could not read this YouTube video.");
    }
    const doc = buildYouTubeDocument(info);
    const segments = Array.isArray(info.segments) ? info.segments.length : 0;
    return {
      adapter: "youtube",
      trusted: true,
      title: doc.title,
      url: doc.url,
      sourceType: "video",
      text: doc.body,
      quality: {
        root: "video",
        chars: doc.body.length,
        linkDensity: 0,
        // Transcript lines are the body's paragraphs. Reporting 0 here made
        // short transcripts fail the server's readability node even though
        // trusted adapters skip the local quality gate.
        paragraphs: transcriptLines(info.segments).length,
        password: false,
      },
      youtube: {
        videoId: info.videoId,
        language: info.language || "",
        automatic: Boolean(info.automatic),
        transcript: segments > 0,
        segments,
        error: info.error || "",
      },
      warnings: info.error ? [String(info.error)] : [],
    };
  },
};
