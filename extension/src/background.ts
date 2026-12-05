// mem2 collector: read pages at the edge and POST them to /capture.
//
// The server never fetches a URL. This worker extracts the readable text of a
// page with chrome.scripting and sends the same JSON a person pasting into the
// UI would send. Automatic capture is filtered here, in the browser: nothing
// about a skipped page is sent anywhere.
//
// Only the server URL and API key are stored (chrome.storage.local). A short
// session map remembers what was already captured.

import {
  authBlocked,
  blockAuth,
  evaluate,
  getSettings,
  markSeen,
  markSkipped,
  matchingPattern,
  normalizedUrl,
  parseUrl,
  readLast,
  readSkipped,
  recordLast,
  saveSettings,
  seenRecently,
} from "./settings";
import {
  REGISTRIES_KEY,
  getCompiledRegistries,
  invalidateRegistries,
  policyFor,
} from "./policy";
import { assessQuality } from "./quality";
import { decideCapture } from "./decision";
import { readDocument, readSelection } from "./adapters";
import type { SelectionInfo } from "./adapters/generic";
import { runInTab } from "./adapters/run";
import { startHighlighter } from "./highlighter";
import { canonicalWatchUrl, isYouTubeUrl, youtubeVideoId } from "./youtube";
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
import type {
  CaptureMessageResponse,
  CapturePayload,
  CaptureResult,
  CompiledRegistry,
  Decision,
  Message,
  PageDocument,
  Preview,
  QueueDrainResponse,
  Settings,
  SiteRuleResult,
  Verdict,
} from "./types";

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
function fitUtf8(
  text: string,
  limit: number,
): { text: string; truncated: boolean } {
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
    return await chrome.permissions.contains({ origins: [`${url.origin}/*`] });
  } catch (_) {
    return false;
  }
}

/// The local capture policy: user filters first, then the user's site registries,
/// then the YouTube video-only rule. A manual capture bypasses all of it.
function autoVerdict(
  settings: Settings,
  url: string,
  registries: CompiledRegistry[],
): Verdict {
  const verdict = evaluate(settings, url);
  if (!verdict.allowed) return verdict;

  if (isYouTubeUrl(url) && !youtubeVideoId(url)) {
    return { allowed: false, reason: "not a YouTube video page" };
  }

  const policy = policyFor(url, registries);
  // An explicit allowlist entry is the user's override of a registry rule, even
  // in "everything except the blocklist" mode. The blocklist still wins because
  // `evaluate` runs first.
  const allowlisted = Boolean(matchingPattern(settings.allowlist, url));
  if (policy.action === "manual" && !allowlisted) {
    return {
      allowed: false,
      reason: `skipped by the site registry “${policy.registry}” — capture manually if needed`,
      policy,
    };
  }
  return { ...verdict, policy };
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

/// One POST /capture. The idempotency key is supplied by the caller so a queued
/// retry is the same request, not a second document.
async function postCapture(
  settings: Settings,
  payload: CapturePayload,
  idempotencyKey: string,
): Promise<CaptureResult | null> {
  let response: Response;
  try {
    response = await fetch(`${settings.serverUrl}/capture`, {
      method: "POST",
      headers: {
        "content-type": "application/json",
        ...(settings.apiKey
          ? { authorization: `Bearer ${settings.apiKey}` }
          : {}),
        "idempotency-key": idempotencyKey,
      },
      body: JSON.stringify(payload),
    });
  } catch (error) {
    throw new CaptureRequestError(
      `network: ${String((error && (error as Error).message) || error)}`,
      { retryable: true },
    );
  }

  let text = "";
  try {
    text = await response.text();
  } catch (error) {
    throw new CaptureRequestError(
      `network: ${String((error && (error as Error).message) || error)}`,
      { retryable: true },
    );
  }
  let body: Record<string, any> | null = null;
  try {
    body = text ? JSON.parse(text) : null;
  } catch (_) {
    body = null;
  }
  if (!response.ok) {
    if (isAuthStatus(response.status)) {
      // The key is revoked or belongs to a different server. Keep the page in
      // the outbox but stop retrying until the key changes.
      const message = "API key revoked or invalid — open mem2 → Keys";
      await blockAuth(settings.apiKey, settings.serverUrl, message);
      if (chrome.alarms) {
        try {
          await chrome.alarms.clear(QUEUE_ALARM);
        } catch (_) {
          // The drain refuses to run while the block is set.
        }
      }
      throw new CaptureRequestError(message, {
        status: response.status,
        retryable: false,
      });
    }
    const message =
      (body && body.message) || text || response.statusText || "request failed";
    throw new CaptureRequestError(`${response.status}: ${message}`, {
      status: response.status,
      retryable: isRetryableStatus(response.status),
    });
  }
  return body as CaptureResult | null;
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
  // Selection captures omit the URL field so the server cannot refresh (and
  // replace) the full-page document. The source URL goes in the body instead,
  // where it is searchable and cannot overwrite anything. A pathological URL
  // must not eat the whole body budget.
  const suffix =
    mode === "selection" && page.url
      ? `\n\nSource: ${page.url.slice(0, 2_000)}`
      : "";
  const reserve = new TextEncoder().encode(suffix).length;
  const fitted = fitUtf8(text, Math.max(1_000, MAX_CAPTURE_BYTES - reserve));
  const payload: CapturePayload = {
    body: fitted.text + suffix,
    source_type: mode === "selection" ? "note" : page.sourceType || "web",
  };
  if (page.title) {
    payload.title =
      mode === "selection" ? `${page.title} — selection` : page.title;
  }
  if (mode === "page") {
    const url = page.canonicalUrl || page.url;
    if (url) payload.url = url;
  }
  return { payload, truncated: fitted.truncated };
}

function selectionDocument(selection: SelectionInfo): PageDocument {
  return {
    adapter: "selection",
    trusted: true,
    title: selection.title || "",
    url: selection.url || "",
    canonicalUrl: selection.url || "",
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
      const tab = await chrome.tabs.get(tabId);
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

async function flashBadge(
  tabId: number | null | undefined,
  text: string,
  ok: boolean,
): Promise<void> {
  if (!Number.isInteger(tabId)) return;
  try {
    await chrome.action.setBadgeBackgroundColor({
      tabId: tabId as number,
      color: ok ? "#2e7d32" : "#c62828",
    });
    await chrome.action.setBadgeText({ tabId: tabId as number, text });
    setTimeout(() => {
      chrome.action
        .setBadgeText({ tabId: tabId as number, text: "" })
        .catch(() => {});
    }, 5000);
  } catch (_) {
    // Badge feedback is optional; a missing badge must not fail the capture.
  }
}

async function captureAndFlash(
  tabId: number,
  mode: "page" | "selection",
): Promise<CaptureMessageResponse["result"]> {
  try {
    const result = await capture(tabId, mode, 0);
    await flashBadge(
      tabId,
      result.queued ? "…" : result.status === "created" ? "✓" : "↻",
      true,
    );
    if (mode === "page" && result.url) {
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
    await flashBadge(tabId, "!", false);
    throw error;
  }
}

// URLs currently being captured by the automatic path. This stops the URL-change
// and "complete" events for the same navigation from racing each other.
const inFlight = new Set<string>();

async function autoCapture(
  tabId: number,
  rawUrl: string,
  extraDelayMs?: number,
): Promise<void> {
  const key = normalizedUrl(rawUrl);
  if (!key || inFlight.has(key)) return;
  inFlight.add(key);

  try {
    const [settings, registries] = await Promise.all([
      getSettings(),
      getCompiledRegistries(),
    ]);
    if (!settings.apiKey) return;
    // A revoked key would otherwise earn a 401 on every page. Stay idle until
    // the user saves a new key, which clears the block.
    if (await authBlocked(settings.apiKey, settings.serverUrl)) return;

    const verdict = autoVerdict(settings, key, registries);
    if (!verdict.allowed) {
      // User filters and site registries are cheap and deterministic; the popup
      // can explain them without a model call.
      if (verdict.policy) await markSkipped(key, verdict.reason);
      return;
    }
    const expectedVideo = youtubeVideoId(key);
    const canonical = expectedVideo ? canonicalWatchUrl(expectedVideo) : "";
    if (
      (await seenRecently(key, settings.recaptureMinutes)) ||
      (canonical && (await seenRecently(canonical, settings.recaptureMinutes)))
    ) {
      return;
    }

    // A history.pushState event gives no "complete" signal, so SPA navigations
    // get a small settle delay on top of the configured one.
    const delayMs = Math.max(settings.delaySeconds * 1000, extraDelayMs || 0);
    const page = await readDocument(tabId, delayMs, key);

    // The tab may have navigated while the page settled. YouTube redirects
    // (youtu.be, /shorts/) are compared through the video id, not the URL.
    if (expectedVideo) {
      if (page.youtube?.videoId !== expectedVideo) return;
    } else if (
      normalizedUrl(page.url) !== key &&
      normalizedUrl(page.canonicalUrl) !== key
    ) {
      return;
    }

    const text = cleanText(page.text);
    const quality = assessQuality(settings, page, text);
    if (!quality.ok) {
      await markSkipped(key, quality.reason);
      return;
    }

    // The server owns off/ambiguous/all. Sending every plausible candidate keeps
    // the server's `all` mode honest; in `ambiguous` mode it answers confidently
    // classified pages without calling the model.
    let decision: Decision = { decision: "keep", degraded: true };
    if (settings.decisions) {
      decision = await decideCapture(settings, page, text);
    }
    if (decision.decision === "skip") {
      await markSkipped(key, "the server's decision model skipped it");
      return;
    }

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
      // be retried on every reload. Remember it and stop for the recapture window.
      if (error instanceof CaptureRequestError && error.status) {
        // markSeen clears any old skip, so record the reason afterwards.
        await markSeen(key);
        await markSkipped(key, `server rejected the capture: ${error.message}`);
      }
      throw error;
    }
    const result = delivery.result;

    await markSeen(key);
    if (page.url && normalizedUrl(page.url) !== key) {
      await markSeen(normalizedUrl(page.url));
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
    await recordLast({
      mode: "auto",
      url: rawUrl,
      error: String((error && (error as Error).message) || error),
    });
  } finally {
    inFlight.delete(key);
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
        if (
          error instanceof CaptureRequestError &&
          error.retryable &&
          attempts < MAX_ATTEMPTS
        ) {
          await markRetry(item.id, error.message);
          break;
        }
        await removeQueued(item.id);
        dropped += 1;
        await recordLast({
          mode: "retry",
          url: item.url || "",
          error: `dropped from outbox: ${String(
            (error && (error as Error).message) || error,
          )}`,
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

/// True for a quick-rule pattern for `host`. Broader parent domains and other
/// globs are deliberately not considered equal: clicking "Always allow" on a
/// subdomain must not silently unblock every sibling or an entire site.
function isHostRule(pattern: string, host: string): boolean {
  const value = String(pattern || "")
    .trim()
    .toLowerCase();
  return hostRulesFor(host).includes(value);
}

/// Adds or removes a user rule for the current tab. "Allow" removes the
/// host/subdomain blocklist entries first, because the blocklist always wins;
/// "block" adds them and drops stale allowlist entries for the same host. A
/// broader blocklist rule is left alone and the popup explains that it still
/// wins.
async function setSiteRule(
  tabId: number,
  action: "allow" | "block",
): Promise<SiteRuleResult> {
  if (action !== "allow" && action !== "block") {
    throw new Error("Unknown site rule.");
  }

  let tab: chrome.tabs.Tab | null = null;
  try {
    tab = await chrome.tabs.get(tabId);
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
  if (action === "block") {
    const blocked = matchingPattern(settings.blocklist, url);
    if (!blocked) {
      settings.blocklist = [
        ...settings.blocklist,
        ...rules.filter((rule) => !settings.blocklist.includes(rule)),
      ];
    }
    settings.allowlist = settings.allowlist.filter(
      (pattern) => !isHostRule(pattern, host),
    );
  } else {
    settings.blocklist = settings.blocklist.filter(
      (pattern) => !isHostRule(pattern, host),
    );
    const allowed = matchingPattern(settings.allowlist, url);
    if (!allowed) {
      settings.allowlist = [
        ...settings.allowlist,
        ...rules.filter((rule) => !settings.allowlist.includes(rule)),
      ];
    }
  }
  await saveSettings(settings);

  const registries = await getCompiledRegistries();
  const verdict = autoVerdict(settings, url, registries);
  const policy = verdict.policy || policyFor(url, registries);
  return {
    host,
    action,
    verdict,
    policy,
    rule: {
      host,
      mode: settings.mode,
      blockedBy: matchingPattern(settings.blocklist, url),
      allowedBy: matchingPattern(settings.allowlist, url),
    },
    settings: {
      mode: settings.mode,
      allowlist: settings.allowlist,
      blocklist: settings.blocklist,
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
  const lines = highlights
    .map((text, index) => `${index + 1}. ${text}`)
    .join("\n\n");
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
    await flashBadge(tabId, delivery.queued ? "…" : "✓", true);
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
  const [settings, registries] = await Promise.all([
    getSettings(),
    getCompiledRegistries(),
  ]);
  const page = await readDocument(tabId, 0);
  const text = cleanText(page.text);
  const fitted = fitUtf8(text, MAX_CAPTURE_BYTES);
  const selection = await readSelection(tabId);
  const verdict = autoVerdict(settings, page.url, registries);
  const policy = verdict.policy || policyFor(page.url, registries);
  const quality = assessQuality(settings, page, text);
  const seen = await seenRecently(
    normalizedUrl(page.url),
    settings.recaptureMinutes,
  );
  const skip = await readSkipped(normalizedUrl(page.url));
  const rule = {
    host: siteHostFor(page.url),
    mode: settings.mode,
    blockedBy: matchingPattern(settings.blocklist, page.url),
    allowedBy: matchingPattern(settings.allowlist, page.url),
  };

  return {
    configured: Boolean(parseUrl(settings.serverUrl)),
    hasPermission: await hasServerAccess(settings.serverUrl),
    apiKeySet: Boolean(settings.apiKey),
    autoCapture: settings.autoCapture,
    mode: settings.mode,
    minChars: settings.minChars,
    decisions: settings.decisions,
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
      mode: settings.mode,
      decisions: settings.decisions,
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
    const active = await runInTab(message.tabId, startHighlighter, [], null);
    return { ok: true, active: Boolean(active) };
  }
  if (message.type === "save-highlights") {
    return { ok: true, ...(await saveHighlights(sender, message)) };
  }
  throw new Error(`Unknown message: ${(message as { type: string }).type}`);
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (
    !message ||
    typeof (message as { type?: unknown }).type !== "string"
  ) {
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
if (chrome.storage && chrome.storage.onChanged) {
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area === "local" && changes[REGISTRIES_KEY]) invalidateRegistries();
  });
}

// Automatic capture. tab.url is readable because the manifest requests http(s)
// host permissions; chrome://, extension pages and local files never match.
chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" && tab.url) {
    autoCapture(tabId, tab.url);
  } else if (changeInfo.url && changeInfo.status === undefined) {
    // A client-side history change (SPA route) has a URL but no loading state.
    autoCapture(tabId, changeInfo.url, 800);
  }
});

function createMenus(): void {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "mem2-page",
      title: "Save page to mem2",
      contexts: ["page"],
    });
    chrome.contextMenus.create({
      id: "mem2-selection",
      title: "Save selection to mem2",
      contexts: ["selection"],
    });
  });
}

function wake(): void {
  createMenus();
  drainQueue().catch((error) => {
    console.warn("mem2 outbox", error);
  });
}

chrome.runtime.onInstalled.addListener(wake);
chrome.runtime.onStartup.addListener(wake);

if (chrome.alarms && chrome.alarms.onAlarm) {
  chrome.alarms.onAlarm.addListener((alarm) => {
    if (alarm.name !== QUEUE_ALARM) return;
    drainQueue().catch((error) => {
      console.warn("mem2 outbox", error);
    });
  });
}

// A service worker starts on demand. Re-arm the outbox alarm after a restart;
// chrome.alarms is allowed to drop an alarm when the browser was closed.
readQueue()
  .then(scheduleAlarm)
  .catch(() => {});

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab || !Number.isInteger(tab.id)) return;
  const mode = info.menuItemId === "mem2-selection" ? "selection" : "page";
  captureAndFlash(tab.id as number, mode).catch((error) => {
    console.warn("mem2 capture failed", error);
  });
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== "capture-page" && command !== "capture-selection") return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !Number.isInteger(tab.id)) return;
  const mode = command === "capture-selection" ? "selection" : "page";
  captureAndFlash(tab.id as number, mode).catch((error) => {
    console.warn("mem2 capture failed", error);
  });
});
