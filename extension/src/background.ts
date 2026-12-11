// mem2 Capture: read pages at the edge and POST them to /documents.
//
// The server never fetches a URL. This worker extracts the readable text of a
// page with chrome.scripting and sends the same JSON a person pasting into the
// UI would send. Automatic capture is filtered here, in the browser: nothing
// about a skipped page is sent anywhere.
//
// Only the server URL and API key are stored (browser.storage.local). A short
// session map remembers what was already captured.

import { isAppLocale, uiString, type AppLocale, type UiStringKey } from "mem2-ui/locale.js";

import { readDocument, readSelection } from "./adapters";
import type { SelectionInfo } from "./adapters/generic";
import { runInTab } from "./adapters/run";
import { decideCapture } from "./decision";
import { startHighlighter, type HighlighterStrings } from "./highlighter";
import { mem2CreateDocument } from "./mem2-client";
import { applySiteRule, matchingSiteRule, runPipeline } from "./pipeline";
import { REGISTRIES_KEY, getCompiledRegistries, invalidateRegistries, policyFor } from "./policy";
import { assessQuality, qualitySummary } from "./quality";
import {
  QUEUE_ALARM,
  MAX_ATTEMPTS,
  dueQueue,
  enqueue,
  isAuthStatus,
  isRetryableStatus,
  markRetry,
  queueInfo,
  readQueue,
  removeQueued,
  scheduleAlarm,
} from "./queue";
import {
  authBlocked,
  blockAuth,
  getSettings,
  markSeen,
  markSkipped,
  normalizedUrl,
  parseUrl,
  pipelineQuality,
  readLast,
  readSkipped,
  recordLast,
  saveSettings,
  SETTINGS_KEY,
  visitBucket,
} from "./settings";
import {
  actionIcon,
  capturedStatus,
  errorStatus,
  offStatus,
  pageStatus,
  queuedStatus,
  skippedStatus,
  type ActionState,
} from "./status";
import { autoPushSettings } from "./sync";
import type {
  CaptureMessageResponse,
  CapturePayload,
  CaptureResult,
  CompiledRegistry,
  Message,
  PageDocument,
  Preview,
  QueueDrainResponse,
  Settings,
  SiteRuleResult,
  SkipEntry,
  Verdict,
} from "./types";
import { canonicalWatchUrl, youtubeVideoId } from "./youtube";

// Leave room for the JSON envelope under the server's 1 MiB default body limit.
const MAX_CAPTURE_BYTES = 900_000;

function cleanText(text: unknown): string {
  return String(text || "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/// Cuts a string to a UTF-8 byte budget without splitting a code point.
function fitUtf8(text: string, limit: number): { text: string; truncated: boolean } {
  const encoder = new TextEncoder();
  if (encoder.encode(text).length <= limit) {
    return { text, truncated: false };
  }
  let low = 0;
  let high = text.length;
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    if (encoder.encode(text.slice(0, mid)).length <= limit) {
      low = mid;
    } else {
      high = mid - 1;
    }
  }
  // Do not leave half of a surrogate pair at the end.
  if (low > 0 && /[\uD800-\uDBFF]/.test(text[low - 1])) low -= 1;
  return { text: text.slice(0, low), truncated: true };
}

async function hasServerAccess(serverUrl: string): Promise<boolean> {
  const url = parseUrl(serverUrl);
  if (!url) return false;
  try {
    return await browser.permissions.contains({ origins: [`${url.origin}/*`] });
  } catch (_) {
    return false;
  }
}

/// A URL-only preview of the pipeline. Page-dependent nodes are treated as a
/// pass so later URL matchers still apply; the real capture path loads the page.
/// The popup uses the page-aware preview instead, and the quick site-rule
/// buttons only need the pinned global lists and URL matchers.
async function autoVerdict(
  settings: Settings,
  url: string,
  registries: CompiledRegistry[],
): Promise<Verdict> {
  if (!settings.autoCapture) {
    return { allowed: false, reason: "auto-capture is off" };
  }
  const outcome = await runPipeline(settings.pipeline, {
    settings,
    url,
    registries,
  });
  return {
    allowed: outcome.action === "capture",
    reason: outcome.reason,
    policy: outcome.policy,
  };
}

/// Applies one toolbar state to a tab: icon, badge and tooltip together. The
/// action API is optional in stripped-down browsers (and per-tab calls are
/// not honoured everywhere, e.g. Firefox), so each call fails soft on its own
/// and a failure here must never affect capture.
async function applyActionState(
  tabId: number | null | undefined,
  state: ActionState,
): Promise<void> {
  if (!Number.isInteger(tabId)) return;
  const id = tabId as number;
  const calls: (() => Promise<unknown>)[] = [
    () => browser.action.setTitle({ tabId: id, title: state.title }),
    () => browser.action.setIcon({ tabId: id, path: actionIcon(state.status) }),
    () =>
      browser.action.setBadgeBackgroundColor({
        tabId: id,
        color: state.badgeColor,
      }),
    () => browser.action.setBadgeText({ tabId: id, text: state.badge }),
    () => browser.action.setBadgeTextColor({ tabId: id, color: "#ffffff" }),
  ];
  for (const call of calls) {
    try {
      await call();
    } catch (_) {
      // The toolbar is feedback, not a dependency.
    }
  }
}

/// Recomputes the icon from the settings and the URL-only pipeline. This is what
/// runs when the user switches tabs, before any page is read.
async function refreshTabStatus(tabId: number, rawUrl?: string): Promise<void> {
  try {
    let url = normalizedUrl(rawUrl);
    if (!url) {
      const tab = await browser.tabs.get(tabId);
      url = normalizedUrl(tab.url);
    }
    const [settings, registries] = await Promise.all([getSettings(), getCompiledRegistries()]);
    const hasPermission = await hasServerAccess(settings.serverUrl);
    const auth = await authBlocked(settings.apiKey, settings.serverUrl);
    const verdict =
      url && settings.autoCapture && settings.apiKey && hasPermission && !auth
        ? await autoVerdict(settings, url, registries)
        : null;
    await applyActionState(
      tabId,
      pageStatus({
        configured: Boolean(parseUrl(settings.serverUrl)),
        hasPermission,
        apiKeySet: Boolean(settings.apiKey),
        autoCapture: settings.autoCapture,
        authError: auth ? auth.message : null,
        supported: Boolean(url),
        verdict,
      }),
    );
  } catch (_) {
    // A closed tab or a storage hiccup leaves the previous icon in place.
  }
}

function refreshActiveTabStatus(): void {
  void (async () => {
    try {
      const [tab] = await browser.tabs.query({ active: true, lastFocusedWindow: true });
      if (tab && Number.isInteger(tab.id)) {
        await refreshTabStatus(tab.id as number, tab.url);
      }
    } catch (_) {
      // No active tab (or a browser without lastFocusedWindow): nothing to refresh.
    }
  })();
}

class CaptureRequestError extends Error {
  status: number;
  retryable: boolean;

  constructor(
    message: string,
    { status = 0, retryable = true }: { status?: number; retryable?: boolean } = {},
  ) {
    super(message);
    this.name = "CaptureRequestError";
    this.status = status;
    this.retryable = retryable;
  }
}

interface DeliveryMeta {
  mode: string;
  title: string;
  url: string;
  sourceUrl: string;
}

interface Delivery {
  result: CaptureResult | null;
  queued: boolean;
}

/// One POST /documents. The idempotency key is supplied by the caller so a queued
/// retry is the same request, not a second document.
async function postCapture(
  settings: Settings,
  payload: CapturePayload,
  idempotencyKey: string,
): Promise<CaptureResult | null> {
  const { data, error, response } = await mem2CreateDocument(settings, payload, idempotencyKey);
  if (!response) {
    // No response at all: the fetch itself failed (offline, DNS, timeout).
    // The generated client returns that failure as `error` rather than
    // throwing it.
    throw new CaptureRequestError(
      `network: ${String((error as { message?: unknown })?.message || error)}`,
      { retryable: true },
    );
  }
  if (!response.ok) {
    if (isAuthStatus(response.status)) {
      // The key is revoked or belongs to a different server. Keep the page in
      // the outbox but stop retrying until the key changes.
      const message = "API key revoked or invalid — open mem2 → Settings → API keys";
      await blockAuth(settings.apiKey, settings.serverUrl, message);
      if (browser.alarms) {
        try {
          await browser.alarms.clear(QUEUE_ALARM);
        } catch (_) {
          // The drain refuses to run while the block is set.
        }
      }
      throw new CaptureRequestError(message, {
        status: response.status,
        retryable: false,
      });
    }
    const detail =
      typeof error === "string"
        ? error
        : error && typeof error === "object"
          ? String((error as { message?: unknown }).message || "")
          : "";
    const message = detail || response.statusText || "request failed";
    throw new CaptureRequestError(`${response.status}: ${message}`, {
      status: response.status,
      retryable: isRetryableStatus(response.status),
    });
  }
  return (data ?? null) as CaptureResult | null;
}

/// Attempts a capture and falls back to the outbox for retryable failures. A
/// validation error is returned to the caller: queueing a request the server will
/// reject forever only hides the problem.
async function deliver(
  settings: Settings,
  payload: CapturePayload,
  meta: DeliveryMeta,
): Promise<Delivery> {
  const key = crypto.randomUUID();
  try {
    const result = await postCapture(settings, payload, key);
    return { result, queued: false };
  } catch (error) {
    if (!(error instanceof CaptureRequestError) || !error.retryable) {
      throw error;
    }
    try {
      await enqueue({
        key,
        payload,
        mode: meta.mode,
        title: meta.title,
        url: meta.url,
        sourceUrl: meta.sourceUrl,
        error: error.message,
      });
    } catch (queueError) {
      throw new CaptureRequestError(
        `${error.message}; outbox failed: ${String(
          (queueError && (queueError as Error).message) || queueError,
        )}`,
        { retryable: false },
      );
    }
    return { result: null, queued: true };
  }
}

function payloadFor(
  page: PageDocument,
  mode: "page" | "selection",
  text: string,
): { payload: CapturePayload; truncated: boolean } {
  // Selection captures omit the URL and identity fields: they are
  // content-addressed by body, so they cannot replace the full-page document.
  // The source URL goes in the body instead, where it is searchable. A
  // pathological URL must not eat the whole body budget.
  const suffix = mode === "selection" && page.url ? `\n\nSource: ${page.url.slice(0, 2_000)}` : "";
  const reserve = new TextEncoder().encode(suffix).length;
  const fitted = fitUtf8(text, Math.max(1_000, MAX_CAPTURE_BYTES - reserve));
  const payload: CapturePayload = {
    body: fitted.text + suffix,
    source_type: mode === "selection" ? "note" : page.sourceType || "web",
  };
  if (page.title) {
    payload.title = mode === "selection" ? `${page.title} — selection` : page.title;
  }
  if (mode === "page") {
    // The retention graph's readability node branches on these numbers later,
    // on the server. They describe the stored body only, so chars counts the
    // fitted (possibly truncated) text, not the pre-truncation page text. The
    // selection suffix above never applies to page captures.
    payload.quality = qualitySummary(page, fitted.text);
    const url = page.url;
    if (url) {
      payload.url = url;
      // Identity is explicit now: the server no longer canonicalises or
      // dedupes by URL. The visited page URL, canonicalised by the shared
      // `urlcanon` crate, is the key, so re-capturing the same page updates it
      // instead of creating a second document. A page with an invalid URL falls
      // back to content addressing.
      payload.external_id = normalizedUrl(url) || url;
    }
  }
  return { payload, truncated: fitted.truncated };
}

/// The bucket keys a capture attempt suppresses: the tab URL it started from
/// and the extracted page URL. They differ for YouTube, where the tab may be
/// youtu.be//shorts/ but the adapter reports the canonical watch URL, and the
/// pipeline's seen check consults both forms.
function captureKeys(key: string, pageUrl: string | undefined): string[] {
  const pageKey = normalizedUrl(pageUrl);
  return pageKey && pageKey !== key ? [key, pageKey] : [key];
}

function selectionDocument(selection: SelectionInfo): PageDocument {
  return {
    adapter: "selection",
    trusted: true,
    title: selection.title || "",
    url: selection.url || "",
    sourceType: "note",
    text: selection.text || "",
    quality: { root: "selection", linkDensity: 0, paragraphs: 0 },
    warnings: [],
  };
}

async function capture(
  tabId: number,
  mode: "page" | "selection",
  delayMs: number,
): Promise<CaptureMessageResponse["result"]> {
  const settings = await getSettings();
  if (!parseUrl(settings.serverUrl)) {
    throw new Error("Set a valid mem2 server URL in the extension options.");
  }

  let tabUrl = "";
  if (mode === "page") {
    try {
      const tab = await browser.tabs.get(tabId);
      tabUrl = (tab && tab.url) || "";
    } catch (_) {
      // The adapter reports a readable error if the tab is gone.
    }
  }
  const page: PageDocument =
    mode === "page"
      ? await readDocument(tabId, delayMs)
      : selectionDocument(await readSelection(tabId));

  const text = cleanText(page.text);
  if (!text) {
    throw new Error(
      mode === "selection"
        ? "Nothing is selected on this page."
        : "This page has no readable text.",
    );
  }

  const { payload, truncated } = payloadFor(page, mode, text);
  const delivery = await deliver(settings, payload, {
    mode,
    title: page.title || "",
    url: page.url || "",
    sourceUrl: tabUrl || page.url || "",
  });
  const result = delivery.result || {
    status: "queued",
    chunk_count: 0,
  };
  return {
    ...result,
    queued: delivery.queued,
    truncated,
    mode,
    title: page.title || "",
    url: page.url || "",
    sourceUrl: tabUrl || page.url || "",
    youtube: page.youtube || null,
  };
}

async function captureAndFlash(
  tabId: number,
  mode: "page" | "selection",
): Promise<CaptureMessageResponse["result"]> {
  try {
    const result = await capture(tabId, mode, 0);
    const chunks = result.chunk_count;
    await applyActionState(
      tabId,
      result.queued
        ? queuedStatus()
        : capturedStatus(
            result.status === "updated"
              ? "updated this page"
              : mode === "page"
                ? `captured ${chunks} chunk${chunks === 1 ? "" : "s"}`
                : "saved the selection",
          ),
    );
    // A queued capture is not stored yet: marking it seen would suppress the
    // page for the rest of the bucket even if the outbox later drops it. The
    // drain marks it seen once the server accepts it.
    if (mode === "page" && result.url && !result.queued) {
      await markSeen(normalizedUrl(result.url));
      if (result.sourceUrl && result.sourceUrl !== result.url) {
        await markSeen(normalizedUrl(result.sourceUrl));
      }
    }
    await recordLast({
      mode: "manual",
      title: result.title || "",
      url: result.url || "",
      status: result.status,
      chunks: result.chunk_count,
      queued: result.queued,
    });
    return result;
  } catch (error) {
    await applyActionState(
      tabId,
      errorStatus(String((error && (error as Error).message) || error)),
    );
    throw error;
  }
}

// URLs currently being captured by the automatic path. This stops the URL-change
// and "complete" events for the same navigation from racing each other. Keyed by
// the canonical bucket key: YouTube variants (youtu.be, watch, /shorts/) of one
// video share a flight key, so they cannot race each other either.
const inFlight = new Set<string>();

async function autoCapture(tabId: number, rawUrl: string, extraDelayMs?: number): Promise<void> {
  const key = normalizedUrl(rawUrl);
  if (!key) return;
  const videoId = youtubeVideoId(key);
  const flightKey = videoId ? normalizedUrl(canonicalWatchUrl(videoId)) || key : key;
  if (inFlight.has(flightKey)) return;
  inFlight.add(flightKey);

  try {
    const [settings, registries] = await Promise.all([getSettings(), getCompiledRegistries()]);
    if (!settings.apiKey) {
      await applyActionState(tabId, offStatus("no API key set; add one in Settings"));
      return;
    }
    // A revoked key would otherwise earn a 401 on every page. Stay idle until
    // the user saves a new key, which clears the block.
    const auth = await authBlocked(settings.apiKey, settings.serverUrl);
    if (auth) {
      await applyActionState(
        tabId,
        errorStatus(auth.message || "API key revoked or invalid — open mem2 → Settings → API keys"),
      );
      return;
    }

    if (!settings.autoCapture) {
      await applyActionState(tabId, offStatus("automatic capture is off"));
      return;
    }

    await applyActionState(tabId, queuedStatus("reading this page"));
    const expectedVideo = youtubeVideoId(key);
    let loadedPage: PageDocument | null = null;
    let loadedText = "";

    const outcome = await runPipeline(settings.pipeline, {
      settings,
      url: key,
      registries,
      trackVisits: true,
      loadPage: async () => {
        // A history.pushState event gives no "complete" signal, so SPA
        // navigations get a small settle delay on top of the configured one.
        const delayMs = Math.max(settings.delaySeconds * 1000, extraDelayMs || 0);
        const page = await readDocument(tabId, delayMs, key);

        // The tab may have navigated while the page settled. YouTube redirects
        // (youtu.be, /shorts/) are compared through the video id, not the URL.
        if (expectedVideo) {
          if (page.youtube?.videoId !== expectedVideo) return null;
        } else if (normalizedUrl(page.url) !== key) {
          return null;
        }

        const text = cleanText(page.text);
        loadedPage = page;
        loadedText = text;
        return { page, text };
      },
      decide: (page, text, prompt) => decideCapture(settings, page, text, prompt),
    });
    if (outcome.action === "skip") {
      await applyActionState(tabId, skippedStatus(outcome.reason));
      if (!outcome.silent) await markSkipped(key, outcome.reason);
      return;
    }
    if (!loadedPage) {
      await applyActionState(
        tabId,
        skippedStatus("the page navigated away before it could be read"),
      );
      return;
    }
    const page: PageDocument = loadedPage;
    const text = loadedText;

    await applyActionState(tabId, queuedStatus("capturing this page"));
    const { payload, truncated } = payloadFor(page, "page", text);
    let delivery: Delivery;
    try {
      delivery = await deliver(settings, payload, {
        mode: "page",
        title: page.title || "",
        url: page.url || "",
        sourceUrl: page.url || "",
      });
    } catch (error) {
      // A permanent rejection (too large, bad URL, wrong token) would otherwise
      // be retried on every reload. Remember it and keep the page quiet for the
      // rest of the current visit bucket.
      if (error instanceof CaptureRequestError && error.status) {
        // Mark the same keys as the success path (tab URL and page URL), so a
        // YouTube variant of a rejected video stays suppressed too.
        // markSeen clears any old skip, so record the reason afterwards.
        const keys = captureKeys(key, page.url);
        await markSeen(keys);
        for (const seenKey of keys) {
          await markSkipped(seenKey, `server rejected the capture: ${error.message}`);
        }
      }
      throw error;
    }
    const result = delivery.result;
    const chunks = result ? result.chunk_count : 0;
    await applyActionState(
      tabId,
      delivery.queued
        ? queuedStatus()
        : capturedStatus(
            result && result.status === "updated"
              ? "updated this page"
              : `captured ${chunks} chunk${chunks === 1 ? "" : "s"}`,
          ),
    );

    // Only a delivered capture opens the bucket. A queued one is marked seen
    // by drainQueue when the outbox succeeds; if the outbox drops it, the page
    // stays eligible instead of being suppressed for a capture never stored.
    if (!delivery.queued) {
      await markSeen(captureKeys(key, page.url));
    }
    await recordLast({
      mode: "auto",
      title: page.title || "",
      url: page.url || "",
      status: result ? result.status : "queued",
      chunks: result ? result.chunk_count : 0,
      truncated,
      queued: delivery.queued,
    });
  } catch (error) {
    // A page can disappear mid-capture, and the server may be down. Neither is
    // worth a notification; the popup shows the last failure.
    const message = String((error && (error as Error).message) || error);
    await applyActionState(tabId, errorStatus(message));
    await recordLast({
      mode: "auto",
      url: rawUrl,
      error: message,
    });
  } finally {
    inFlight.delete(flightKey);
  }
}

let draining = false;

/// Sends the oldest due outbox items. It stops at the first retryable failure:
/// the likely cause is an unreachable server, and a burst of doomed requests
/// would only delay the next useful retry.
async function drainQueue(): Promise<QueueDrainResponse> {
  if (draining) {
    return { ...(await queueInfo()), drained: 0, dropped: 0 };
  }
  draining = true;
  let drained = 0;
  let dropped = 0;

  try {
    const settings = await getSettings();
    if (!parseUrl(settings.serverUrl) || !settings.apiKey) {
      return { ...(await queueInfo()), drained, dropped };
    }
    // A revoked key pauses the outbox; getSettings has already cleared the block
    // if the key changed, so this only skips the current credential.
    if (await authBlocked(settings.apiKey, settings.serverUrl)) {
      return { ...(await queueInfo()), drained, dropped };
    }

    const due = await dueQueue();
    for (const item of due) {
      try {
        const result = await postCapture(settings, item.payload, item.key);
        await removeQueued(item.id);
        drained += 1;
        // The queued capture is stored now, so it opens the visit bucket the
        // same way a direct delivery would have. Notes (selections and
        // highlights) never suppress their source page. A dropped item is
        // never marked, so it stays eligible for a later visit.
        if (item.mode === "page") {
          const keys = [
            normalizedUrl(item.sourceUrl),
            normalizedUrl(item.url),
            item.payload.external_id || "",
          ].filter((entry, index, all) => Boolean(entry) && all.indexOf(entry) === index);
          if (keys.length) await markSeen(keys);
        }
        await recordLast({
          mode: "retry",
          title: item.title || "",
          url: item.url || "",
          status: result ? result.status : "queued",
          chunks: result ? result.chunk_count : 0,
        });
      } catch (error) {
        // A rejected key is not a reason to drop the page. postCapture has
        // recorded the block and cleared the alarm; stop here and keep the item.
        if (error instanceof CaptureRequestError && isAuthStatus(error.status)) {
          break;
        }
        const attempts = (Number(item.attempts) || 0) + 1;
        if (error instanceof CaptureRequestError && error.retryable && attempts < MAX_ATTEMPTS) {
          await markRetry(item.id, error.message);
          break;
        }
        await removeQueued(item.id);
        dropped += 1;
        await recordLast({
          mode: "retry",
          url: item.url || "",
          error: `dropped from outbox: ${String((error && (error as Error).message) || error)}`,
        });
      }
    }
  } finally {
    draining = false;
    try {
      await scheduleAlarm(await readQueue());
    } catch (_) {
      // The alarm is an optimization; the next startup still drains.
    }
  }

  return { ...(await queueInfo()), drained, dropped };
}

/// A bare host for the user's own site rules. Stripping `www.` makes the rule
/// cover the common alternate form too.
function siteHostFor(rawUrl: string): string {
  const url = parseUrl(rawUrl);
  if (!url) return "";
  return url.hostname.toLowerCase().replace(/^www\./, "");
}

/// The two URLPatterns a quick rule writes: the host itself and its subdomains.
function hostRulesFor(host: string): string[] {
  return [`*://${host}/*`, `*://*.${host}/*`];
}

/// Adds or removes a host rule on the pinned global lists. A block rule goes to
/// the global blocklist; an allow rule goes to the global allowlist and is
/// removed from the blocklist (and the other way round).
async function setSiteRule(tabId: number, action: "allow" | "block"): Promise<SiteRuleResult> {
  if (action !== "allow" && action !== "block") {
    throw new Error("Unknown site rule.");
  }

  let tab: chrome.tabs.Tab | null = null;
  try {
    tab = await browser.tabs.get(tabId);
  } catch (_) {
    // The caller gets a readable error below.
  }
  const url = normalizedUrl(tab && tab.url);
  const host = siteHostFor(url);
  if (!url || !host) {
    throw new Error("This tab has no http(s) URL.");
  }
  const rules = hostRulesFor(host);

  const settings = await getSettings();
  settings.pipeline = applySiteRule(settings.pipeline, action, rules);
  await saveSettings(settings);
  // Quick rules rewrite the pipeline, so automatic sync should upload them too.
  void autoPushSettings().catch((error) => {
    console.warn("Settings sync failed", error);
  });

  const registries = await getCompiledRegistries();
  const verdict = await autoVerdict(settings, url, registries);
  const policy = verdict.policy || policyFor(url, registries);
  await refreshTabStatus(tabId, url);
  return {
    host,
    action,
    verdict,
    policy,
    rule: {
      host,
      blockedBy: matchingSiteRule(settings.pipeline, url, "block"),
      allowedBy: matchingSiteRule(settings.pipeline, url, "allow"),
    },
  };
}

/// Saves the passages collected by the page highlighter as one note. The page
/// URL is a source line in the body, not the document URL: a note must never
/// replace the full-page capture for the same URL.
async function saveHighlights(
  sender: chrome.runtime.MessageSender,
  message: Extract<Message, { type: "save-highlights" }>,
): Promise<{
  queued: boolean;
  count: number;
  truncated: boolean;
  status: string;
}> {
  const settings = await getSettings();
  if (!parseUrl(settings.serverUrl)) {
    throw new Error("Set a valid mem2 server URL in the extension options.");
  }

  const highlights = Array.isArray(message.highlights)
    ? message.highlights
        .map((text) => String(text || "").trim())
        .filter(Boolean)
        .slice(0, 200)
    : [];
  if (!highlights.length) {
    throw new Error("Select some text first.");
  }

  const url = normalizedUrl(message.url) || "";
  const title = String(message.title || "").trim();
  const lines = highlights.map((text, index) => `${index + 1}. ${text}`).join("\n\n");
  // A pathological URL must not eat the whole body budget.
  const source = url ? `\n\nSource: ${url.slice(0, 2_000)}` : "";
  const reserve = new TextEncoder().encode(source).length;
  const fitted = fitUtf8(lines, Math.max(1_000, MAX_CAPTURE_BYTES - reserve));

  const delivery = await deliver(
    settings,
    {
      body: fitted.text + source,
      title: `${title || "Untitled page"} — highlights`,
      source_type: "note",
    },
    {
      mode: "highlights",
      title,
      url,
      sourceUrl: url,
    },
  );

  const tabId = sender && sender.tab ? sender.tab.id : null;
  if (Number.isInteger(tabId)) {
    await applyActionState(
      tabId,
      delivery.queued
        ? queuedStatus()
        : capturedStatus(
            `saved ${highlights.length} highlight${highlights.length === 1 ? "" : "s"}`,
          ),
    );
  }
  await recordLast({
    mode: "highlights",
    title,
    url,
    status: delivery.result ? delivery.result.status : "queued",
    chunks: delivery.result ? delivery.result.chunk_count : 0,
    queued: delivery.queued,
    truncated: fitted.truncated,
  });

  return {
    queued: delivery.queued,
    count: highlights.length,
    truncated: fitted.truncated,
    status: delivery.result ? delivery.result.status : "queued",
  };
}

async function preview(tabId: number): Promise<Preview> {
  const [settings, registries] = await Promise.all([getSettings(), getCompiledRegistries()]);
  const page = await readDocument(tabId, 0);
  const text = cleanText(page.text);
  const fitted = fitUtf8(text, MAX_CAPTURE_BYTES);
  const selection = await readSelection(tabId);
  const outcome = await runPipeline(settings.pipeline, {
    settings,
    url: page.url,
    registries,
    page,
    text,
    // The popup shows whether local policy would let the page through; the
    // decision model is consulted only by the real capture path.
    decide: async () => ({ decision: "keep", degraded: true }),
  });
  const verdict = settings.autoCapture
    ? {
        allowed: outcome.action === "capture",
        reason: outcome.reason,
        policy: outcome.policy,
      }
    : { allowed: false, reason: "auto-capture is off" };
  const policy = outcome.policy || policyFor(page.url, registries);
  const quality = assessQuality(pipelineQuality(settings.pipeline), page, text);
  const pageUrl = normalizedUrl(page.url);
  const videoId = youtubeVideoId(pageUrl);
  const seenUrls = videoId ? [pageUrl, canonicalWatchUrl(videoId)] : [pageUrl];
  const seen = (await visitBucket(seenUrls, settings.recaptureMinutes)) === "same";
  // Mirror the seen check's keys: a rejection may have been recorded under
  // the tab URL variant or the canonical page URL.
  let skip: SkipEntry | null = null;
  for (const seenUrl of seenUrls) {
    skip = await readSkipped(normalizedUrl(seenUrl));
    if (skip) break;
  }
  const rule = {
    host: siteHostFor(page.url),
    blockedBy: matchingSiteRule(settings.pipeline, page.url, "block"),
    allowedBy: matchingSiteRule(settings.pipeline, page.url, "allow"),
  };
  const hasPermission = await hasServerAccess(settings.serverUrl);
  const auth = await authBlocked(settings.apiKey, settings.serverUrl);
  await applyActionState(
    tabId,
    pageStatus({
      configured: Boolean(parseUrl(settings.serverUrl)),
      hasPermission,
      apiKeySet: Boolean(settings.apiKey),
      autoCapture: settings.autoCapture,
      authError: auth ? auth.message : null,
      supported: Boolean(normalizedUrl(page.url)),
      verdict,
    }),
  );

  return {
    configured: Boolean(parseUrl(settings.serverUrl)),
    hasPermission,
    apiKeySet: Boolean(settings.apiKey),
    autoCapture: settings.autoCapture,
    serverUrl: settings.serverUrl,
    title: page.title || "",
    url: page.url || "",
    chars: text.length,
    bytes: new TextEncoder().encode(text).length,
    truncated: fitted.truncated,
    preview: text.slice(0, 600),
    selectionChars: cleanText(selection.text).length,
    auto: verdict,
    policy,
    quality,
    rule,
    seen,
    skip,
    queue: await queueInfo(),
    youtube: page.youtube || null,
    last: await readLast(),
  };
}

/// Toolbar text for the page-injected highlighter, in the stored locale.
/// The key mirrors LOCALE_KEY in ./locale.ts (importing that module would
/// pull the Paraglide runtime into the worker); the strings themselves come
/// from the shared ui dictionary — the worker has no Paraglide catalogs.
async function highlighterStrings(): Promise<HighlighterStrings> {
  let locale: AppLocale = "en";
  try {
    const stored = await browser.storage.local.get("mem2.lang");
    if (isAppLocale(stored["mem2.lang"])) locale = stored["mem2.lang"];
  } catch (_) {
    // Fall through with English, like an unreadable store elsewhere.
  }
  const text = (key: UiStringKey): string => uiString(locale, key);
  const forms = (one: UiStringKey, few: UiStringKey, many: UiStringKey, other: UiStringKey) => ({
    one: text(one),
    few: text(few),
    many: text(many),
    other: text(other),
  });
  return {
    locale,
    save: text("highlightSave"),
    clear: text("highlightClear"),
    cancel: text("highlightCancel"),
    saving: text("highlightSaving"),
    selectFirst: text("highlightSelectFirst"),
    saveFailed: text("highlightSaveFailed"),
    savedToOutbox: text("highlightSavedToOutbox"),
    highlightCount: forms(
      "highlightCountOne",
      "highlightCountFew",
      "highlightCountMany",
      "highlightCountOther",
    ),
    highlightSaved: forms(
      "highlightSavedOne",
      "highlightSavedFew",
      "highlightSavedMany",
      "highlightSavedOther",
    ),
  };
}

async function handleMessage(
  message: Message,
  sender: chrome.runtime.MessageSender,
): Promise<unknown> {
  if (message.type === "status") {
    const settings = await getSettings();
    return {
      ok: true,
      serverUrl: settings.serverUrl,
      configured: Boolean(parseUrl(settings.serverUrl)),
      hasPermission: await hasServerAccess(settings.serverUrl),
      apiKeySet: Boolean(settings.apiKey),
      autoCapture: settings.autoCapture,
      ...(await queueInfo()),
      last: await readLast(),
    };
  }
  if (message.type === "preview") {
    return { ok: true, preview: await preview(message.tabId) };
  }
  if (message.type === "capture") {
    return {
      ok: true,
      result: await captureAndFlash(message.tabId, message.mode),
    };
  }
  if (message.type === "queue-status") {
    return { ok: true, ...(await queueInfo()) };
  }
  if (message.type === "queue-wake") {
    // A saved key may have cleared an auth block. Re-arm the alarm so the
    // outbox resumes without waiting for the next browser start.
    const settings = await getSettings();
    if (parseUrl(settings.serverUrl) && settings.apiKey) {
      await scheduleAlarm(await readQueue());
    }
    return { ok: true, ...(await queueInfo()) };
  }
  if (message.type === "queue-drain") {
    return { ok: true, ...(await drainQueue()) };
  }
  if (message.type === "site-rule") {
    return { ok: true, ...(await setSiteRule(message.tabId, message.action)) };
  }
  if (message.type === "highlight") {
    const active = await runInTab(
      message.tabId,
      startHighlighter,
      [await highlighterStrings()],
      null,
    );
    return { ok: true, active: Boolean(active) };
  }
  if (message.type === "save-highlights") {
    return { ok: true, ...(await saveHighlights(sender, message)) };
  }
  throw new Error(`Unknown message: ${(message as { type: string }).type}`);
}

browser.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || typeof (message as { type?: unknown }).type !== "string") {
    return false;
  }
  handleMessage(message as Message, _sender).then(
    (response) => sendResponse(response),
    (error) =>
      sendResponse({
        ok: false,
        error: String((error && (error as Error).message) || error),
      }),
  );
  return true;
});

// A registry upload or removal happens in the options page, which has its own
// module instance. Drop the worker's compiled copy when storage changes so the
// next page uses the new rules without a restart.
if (browser.storage && browser.storage.onChanged) {
  browser.storage.onChanged.addListener((changes, area) => {
    if (area !== "local") return;
    if (changes[REGISTRIES_KEY]) invalidateRegistries();
    if (changes[SETTINGS_KEY] || changes[REGISTRIES_KEY]) {
      refreshActiveTabStatus();
    }
  });
}

// Automatic capture. tab.url is readable because the manifest requests http(s)
// host permissions; chrome://, extension pages and local files never match.
browser.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" && tab.url) {
    if (normalizedUrl(tab.url)) {
      void autoCapture(tabId, tab.url);
    } else {
      void refreshTabStatus(tabId, tab.url);
    }
  } else if (changeInfo.url && changeInfo.status === undefined) {
    // A client-side history change (SPA route) has a URL but no loading state.
    if (normalizedUrl(changeInfo.url)) {
      void autoCapture(tabId, changeInfo.url, 800);
    } else {
      void refreshTabStatus(tabId, changeInfo.url);
    }
  }
});

// Switching tabs must not leave the icon from the previous page in place.
browser.tabs.onActivated.addListener(({ tabId }) => {
  void refreshTabStatus(tabId);
});

async function createMenus(): Promise<void> {
  await browser.contextMenus.removeAll();
  await browser.contextMenus.create({
    id: "mem2-page",
    title: "Save page to mem2",
    contexts: ["page"],
  });
  await browser.contextMenus.create({
    id: "mem2-selection",
    title: "Save selection to mem2",
    contexts: ["selection"],
  });
}

function wake(): void {
  createMenus().catch((error) => {
    console.warn("mem2 menus", error);
  });
  refreshActiveTabStatus();
  drainQueue().catch((error) => {
    console.warn("mem2 outbox", error);
  });
}

browser.runtime.onInstalled.addListener(wake);
browser.runtime.onStartup.addListener(wake);

if (browser.alarms && browser.alarms.onAlarm) {
  browser.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name !== QUEUE_ALARM) return;
    drainQueue().catch((error) => {
      console.warn("mem2 outbox", error);
    });
  });
}

// The background context (Chromium service worker, Firefox event page)
// starts on demand. Re-arm the outbox alarm after a restart;
// browser.alarms is allowed to drop an alarm when the browser was closed.
readQueue()
  .then(scheduleAlarm)
  .catch(() => {});

browser.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab || !Number.isInteger(tab.id)) return;
  const mode = info.menuItemId === "mem2-selection" ? "selection" : "page";
  captureAndFlash(tab.id as number, mode).catch((error) => {
    console.warn("mem2 Capture failed", error);
  });
});

browser.commands.onCommand.addListener(async (command) => {
  if (command !== "capture-page" && command !== "capture-selection") return;
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  if (!tab || !Number.isInteger(tab.id)) return;
  const mode = command === "capture-selection" ? "selection" : "page";
  captureAndFlash(tab.id as number, mode).catch((error) => {
    console.warn("mem2 Capture failed", error);
  });
});
