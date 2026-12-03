// mem2 collector: read pages at the edge and POST them to /capture.
//
// The server never fetches a URL. This worker extracts the readable text of a
// page with chrome.scripting and sends the same JSON a person pasting into the
// UI would send. Automatic capture is filtered here, in the browser: nothing
// about a skipped page is sent anywhere.
//
// Only the server URL and token are stored (chrome.storage.local). A short
// session map remembers what was already captured.

import {
  evaluate,
  getSettings,
  markSeen,
  normalizedUrl,
  parseUrl,
  readLast,
  recordLast,
  seenRecently,
} from "./settings.js";

// Leave room for the JSON envelope under the server's 1 MiB default body limit.
const MAX_CAPTURE_BYTES = 900_000;

/// Runs inside the page. It must be self-contained: executeScript serialises the
/// function, so it cannot close over anything from this worker.
async function extractPage(delayMs) {
  if (delayMs > 0) {
    await new Promise((resolve) => setTimeout(resolve, delayMs));
  }

  const NOISE = [
    "script",
    "style",
    "noscript",
    "template",
    "svg",
    "canvas",
    "iframe",
    "nav",
    "footer",
    "aside",
    "form",
    "button",
    "dialog",
    "[role='navigation']",
    "[role='banner']",
    "[role='complementary']",
    "[aria-hidden='true']",
    "[hidden]",
  ].join(",");

  const BLOCK = new Set([
    "ADDRESS",
    "ARTICLE",
    "BLOCKQUOTE",
    "BR",
    "DD",
    "DIV",
    "DL",
    "DT",
    "FIELDSET",
    "FIGCAPTION",
    "FIGURE",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "HR",
    "LI",
    "MAIN",
    "OL",
    "P",
    "PRE",
    "SECTION",
    "TABLE",
    "TBODY",
    "TD",
    "TFOOT",
    "TH",
    "THEAD",
    "TR",
    "UL",
  ]);

  const meta = (name) => {
    const el = document.querySelector(
      `meta[property="${name}"], meta[name="${name}"]`,
    );
    return el ? String(el.content || "").trim() : "";
  };

  const title = meta("og:title") || String(document.title || "").trim();
  const url = location.href;

  const source = document.body ? document.body.cloneNode(true) : null;
  if (!source) {
    return { title, url, text: "" };
  }

  source.querySelectorAll(NOISE).forEach((el) => el.remove());

  // Prefer the page's main region, then the largest <article> (some sites mark up
  // every card as an article), then the whole body.
  const candidates = [
    source.querySelector("main"),
    source.querySelector("[role='main']"),
  ].filter(Boolean);
  const articles = Array.from(source.querySelectorAll("article"));
  if (articles.length) {
    articles.sort(
      (a, b) => (b.textContent || "").length - (a.textContent || "").length,
    );
    candidates.push(articles[0]);
  }
  const root = candidates[0] || articles[0] || source;

  const parts = [];
  const walk = (node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = String(node.nodeValue || "").replace(/\s+/g, " ");
      if (text.trim()) parts.push(text);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;

    const block = BLOCK.has(node.tagName);
    if (block) parts.push("\n");
    for (const child of node.childNodes) walk(child);
    if (block) parts.push("\n");
  };
  walk(root);

  const text = parts
    .join("")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();

  return { title, url, text };
}

/// Runs inside the page. Selections are captured as notes without a URL: sending
/// the page URL would hit the server's canonical-URL refresh and replace the full
/// page document with just the selected paragraph.
function extractSelection() {
  const selection = String(window.getSelection() || "").trim();
  return {
    title: String(document.title || "").trim(),
    url: location.href,
    text: selection,
  };
}

function cleanText(text) {
  return String(text || "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/// Cuts a string to a UTF-8 byte budget without splitting a code point.
function fitUtf8(text, limit) {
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

async function hasServerAccess(serverUrl) {
  const url = parseUrl(serverUrl);
  if (!url) return false;
  try {
    return await chrome.permissions.contains({ origins: [`${url.origin}/*`] });
  } catch (_) {
    return false;
  }
}

function friendlyError(error) {
  const message = String((error && error.message) || error);
  if (
    /cannot access|the extensions gallery cannot be scripted|cannot be scripted|missing host permission/i.test(
      message,
    )
  ) {
    return new Error("This page cannot be read by the extension.");
  }
  return new Error(message);
}

async function readTab(tabId, mode, delayMs) {
  if (!Number.isInteger(tabId)) {
    throw new Error("No active tab.");
  }
  let results;
  try {
    results = await chrome.scripting.executeScript({
      target: { tabId },
      func: mode === "selection" ? extractSelection : extractPage,
      args: mode === "selection" ? [] : [delayMs || 0],
    });
  } catch (error) {
    throw friendlyError(error);
  }
  const page = results && results[0] ? results[0].result : null;
  if (!page) {
    throw new Error("The page returned nothing to read.");
  }
  return page;
}

async function postCapture(settings, payload) {
  const response = await fetch(`${settings.serverUrl}/capture`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(settings.token
        ? { authorization: `Bearer ${settings.token}` }
        : {}),
      "idempotency-key": crypto.randomUUID(),
    },
    body: JSON.stringify(payload),
  });

  const text = await response.text();
  let body = null;
  try {
    body = text ? JSON.parse(text) : null;
  } catch (_) {
    body = null;
  }
  if (!response.ok) {
    const message =
      (body && body.message) || text || response.statusText || "request failed";
    throw new Error(`${response.status}: ${message}`);
  }
  return body;
}

function payloadFor(page, mode, text) {
  const fitted = fitUtf8(text, MAX_CAPTURE_BYTES);
  const payload = {
    body: fitted.text,
    source_type: mode === "selection" ? "note" : "web",
  };
  if (page.title) {
    payload.title =
      mode === "selection" ? `${page.title} — selection` : page.title;
  }
  // Selection captures deliberately omit the URL; see extractSelection().
  if (mode === "page" && page.url) {
    payload.url = page.url;
  }
  return { payload, truncated: fitted.truncated };
}

async function capture(tabId, mode, delayMs) {
  const settings = await getSettings();
  if (!parseUrl(settings.serverUrl)) {
    throw new Error("Set a valid mem2 server URL in the extension options.");
  }

  const page = await readTab(tabId, mode, delayMs);
  const text = cleanText(page.text);
  if (!text) {
    throw new Error(
      mode === "selection"
        ? "Nothing is selected on this page."
        : "This page has no readable text.",
    );
  }

  const { payload, truncated } = payloadFor(page, mode, text);
  const result = await postCapture(settings, payload);
  return {
    ...result,
    truncated,
    mode,
    title: page.title || "",
    url: page.url || "",
  };
}

async function flashBadge(tabId, text, ok) {
  if (!Number.isInteger(tabId)) return;
  try {
    await chrome.action.setBadgeBackgroundColor({
      tabId,
      color: ok ? "#2e7d32" : "#c62828",
    });
    await chrome.action.setBadgeText({ tabId, text });
    setTimeout(() => {
      chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    }, 5000);
  } catch (_) {
    // Badge feedback is optional; a missing badge must not fail the capture.
  }
}

async function captureAndFlash(tabId, mode) {
  try {
    const result = await capture(tabId, mode, 0);
    await flashBadge(tabId, result.status === "created" ? "✓" : "↻", true);
    if (mode === "page" && result.url) {
      await markSeen(normalizedUrl(result.url));
    }
    await recordLast({
      mode: "manual",
      title: result.title || "",
      url: result.url || "",
      status: result.status,
      chunks: result.chunk_count,
    });
    return result;
  } catch (error) {
    await flashBadge(tabId, "!", false);
    throw error;
  }
}

// URLs currently being captured by the automatic path. This stops the URL-change
// and "complete" events for the same navigation from racing each other.
const inFlight = new Set();

async function autoCapture(tabId, rawUrl, extraDelayMs) {
  const key = normalizedUrl(rawUrl);
  if (!key || inFlight.has(key)) return;
  inFlight.add(key);

  try {
    const settings = await getSettings();
    if (!settings.token) return;

    const verdict = evaluate(settings, key);
    if (!verdict.allowed) return;
    if (await seenRecently(key, settings.recaptureMinutes)) return;

    // A history.pushState event gives no "complete" signal, so SPA navigations
    // get a small settle delay on top of the configured one.
    const delayMs = Math.max(settings.delaySeconds * 1000, extraDelayMs || 0);
    const page = await readTab(tabId, "page", delayMs);

    // The tab may have navigated while the page settled.
    if (normalizedUrl(page.url) !== key) return;

    const text = cleanText(page.text);
    if (settings.minChars > 0 && text.length < settings.minChars) return;

    const { payload, truncated } = payloadFor(page, "page", text);
    const result = await postCapture(settings, payload);

    await markSeen(key);
    await recordLast({
      mode: "auto",
      title: page.title || "",
      url: page.url || "",
      status: result.status,
      chunks: result.chunk_count,
      truncated,
    });
  } catch (error) {
    // A page can disappear mid-capture, and the server may be down. Neither is
    // worth a notification; the popup shows the last failure.
    await recordLast({
      mode: "auto",
      url: rawUrl,
      error: String((error && error.message) || error),
    });
  } finally {
    inFlight.delete(key);
  }
}

async function preview(tabId) {
  const settings = await getSettings();
  const page = await readTab(tabId, "page", 0);
  const text = cleanText(page.text);
  const fitted = fitUtf8(text, MAX_CAPTURE_BYTES);
  const selection = await readTab(tabId, "selection", 0);
  const verdict = evaluate(settings, page.url);
  const seen = await seenRecently(
    normalizedUrl(page.url),
    settings.recaptureMinutes,
  );

  return {
    configured: Boolean(parseUrl(settings.serverUrl)),
    hasPermission: await hasServerAccess(settings.serverUrl),
    tokenSet: Boolean(settings.token),
    autoCapture: settings.autoCapture,
    mode: settings.mode,
    minChars: settings.minChars,
    serverUrl: settings.serverUrl,
    title: page.title || "",
    url: page.url || "",
    chars: text.length,
    bytes: new TextEncoder().encode(text).length,
    truncated: fitted.truncated,
    preview: text.slice(0, 600),
    selectionChars: cleanText(selection.text).length,
    auto: verdict,
    seen,
    last: await readLast(),
  };
}

async function handleMessage(message) {
  if (message.type === "status") {
    const settings = await getSettings();
    return {
      ok: true,
      serverUrl: settings.serverUrl,
      configured: Boolean(parseUrl(settings.serverUrl)),
      hasPermission: await hasServerAccess(settings.serverUrl),
      tokenSet: Boolean(settings.token),
      autoCapture: settings.autoCapture,
      mode: settings.mode,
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
  throw new Error(`Unknown message: ${message.type}`);
}

chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
  if (!message || typeof message.type !== "string") return false;
  handleMessage(message).then(
    (response) => sendResponse(response),
    (error) =>
      sendResponse({
        ok: false,
        error: String((error && error.message) || error),
      }),
  );
  return true;
});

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

function createMenus() {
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

chrome.runtime.onInstalled.addListener(createMenus);
chrome.runtime.onStartup.addListener(createMenus);

chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (!tab || !Number.isInteger(tab.id)) return;
  const mode = info.menuItemId === "mem2-selection" ? "selection" : "page";
  captureAndFlash(tab.id, mode).catch((error) => {
    console.warn("mem2 capture failed", error);
  });
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command !== "capture-page") return;
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || !Number.isInteger(tab.id)) return;
  captureAndFlash(tab.id, "page").catch((error) => {
    console.warn("mem2 capture failed", error);
  });
});
