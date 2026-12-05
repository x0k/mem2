// Capture decisions.
//
// The server owns the policy: `MEM2_CAPTURE_DECISIONS` is off, ambiguous or all.
// The extension asks for candidates that passed the local site registries and
// quality gate, and the server decides whether the model is needed. A failure or
// an `unsure` answer keeps the page: the local gates already said it was plausible,
// and a model outage must not stop the collector.
//
// The decision is made from the URL, title and readability numbers only. The page
// text stays in the browser unless the page is actually captured, so a sensitive
// article is not uploaded just to ask whether it is worth keeping. The URL is
// reduced to its path (no query or fragment). Decisions are cached in session
// storage by that URL, so a reload does not ask the same question twice.
//
// Site-specific adapters are trusted: they already know the page is a video or a
// document, so they skip this stage entirely.

import { qualitySummary } from "./quality";
import type {
  CaptureDecision,
  Decision,
  PageDocument,
  Settings,
} from "./types";

const CACHE_KEY = "mem2.decisions";
const CACHE_TTL = 6 * 60 * 60 * 1000;
const CACHE_MAX = 200;
const TIMEOUT_MS = 10_000;

interface CacheEntry {
  at: number;
  result: Decision;
}

const memoryCache = new Map<string, CacheEntry>();

function resultOf(body: unknown): Decision {
  const value =
    body && typeof body === "object" ? (body as Record<string, unknown>) : {};
  const decision = ["keep", "skip", "unsure"].includes(
    String(value.decision || ""),
  )
    ? (value.decision as CaptureDecision)
    : "unsure";
  return {
    decision,
    degraded: Boolean(value.degraded),
  };
}

/// The URL sent with a decision. Query strings often carry search terms, tokens
/// or article ids; the path is enough for a capture judgement.
export function decisionUrl(
  page:
    | { canonicalUrl?: string; url?: string }
    | null
    | undefined,
): string {
  try {
    const url = new URL(
      String((page && (page.canonicalUrl || page.url)) || ""),
    );
    if (url.protocol !== "http:" && url.protocol !== "https:") return "";
    url.hash = "";
    url.search = "";
    return url.href;
  } catch (_) {
    return "";
  }
}

async function readCache(): Promise<Record<string, CacheEntry>> {
  try {
    const stored = await chrome.storage.session.get(CACHE_KEY);
    const value = stored[CACHE_KEY];
    if (value && typeof value === "object") {
      return value as Record<string, CacheEntry>;
    }
  } catch (_) {
    // Older Chrome or no session storage: fall back to memory.
  }
  return Object.fromEntries(memoryCache);
}

async function writeCache(cache: Record<string, CacheEntry>): Promise<void> {
  try {
    await chrome.storage.session.set({ [CACHE_KEY]: cache });
  } catch (_) {
    // Fall through to memory.
  }
  memoryCache.clear();
  for (const [key, value] of Object.entries(cache)) memoryCache.set(key, value);
}

async function cached(key: string): Promise<Decision | null> {
  const cache = await readCache();
  const entry = cache[key];
  if (!entry) return null;
  const at = Number(entry.at) || 0;
  if (!at || Date.now() - at > CACHE_TTL) return null;
  return entry.result || null;
}

async function remember(key: string, result: Decision): Promise<void> {
  // A degraded answer is not a decision; caching it would hide the model for the
  // rest of the session after one timeout.
  if (result.degraded || result.decision === "unsure") return;
  const cache = await readCache();
  cache[key] = { at: Date.now(), result };
  const pruned = Object.fromEntries(
    Object.entries(cache)
      .sort((a, b) => b[1].at - a[1].at)
      .slice(0, CACHE_MAX),
  );
  await writeCache(pruned);
}

/// Asks the server whether an already-plausible page should be captured. Returns
/// `{decision, degraded}`; callers only skip on an explicit `skip`.
export async function decideCapture(
  settings: Settings,
  page: PageDocument,
  text: string,
): Promise<Decision> {
  if (!settings.decisions) {
    return { decision: "keep", degraded: true };
  }
  // A site adapter already identified durable content (a video with a transcript,
  // for example). Asking a URL classifier about it would add nothing.
  if (page && page.trusted) {
    return { decision: "keep", degraded: false };
  }

  const url = decisionUrl(page);
  if (!url) {
    return { decision: "unsure", degraded: true };
  }

  const key = url;
  const hit = await cached(key);
  if (hit) return hit;

  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), TIMEOUT_MS);
  try {
    const response = await fetch(`${settings.serverUrl}/decide`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        ...(settings.apiKey
          ? { authorization: `Bearer ${settings.apiKey}` }
          : {}),
      },
      body: JSON.stringify({
        url,
        title: String(page.title || "").slice(0, 300),
        source_type: page.sourceType || "web",
        trusted: Boolean(page.trusted),
        quality: qualitySummary(page, text),
      }),
      signal: controller.signal,
    });

    if (!response.ok) {
      return { decision: "unsure", degraded: true };
    }
    const result = resultOf(await response.json());
    await remember(key, result);
    return result;
  } catch (_) {
    return { decision: "unsure", degraded: true };
  } finally {
    clearTimeout(timer);
  }
}

// Exported for the test harness; not used by the worker.
export { resultOf as _resultOf };
