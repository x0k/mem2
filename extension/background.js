// mem2 collector: extract the page at the edge and POST it to /capture.
//
// The server never fetches the URL. This worker reads the live page with
// chrome.scripting, keeps the readable text, and sends the same JSON a person
// pasting into the UI would send. Nothing is stored locally except the server URL
// and token.

"use strict";

const SETTINGS_KEY = "mem2.settings";
const DEFAULT_SETTINGS = {
  serverUrl: "http://127.0.0.1:8799",
  token: "",
};

// Leave room for the JSON envelope under the server's 1 MiB default body limit.
const MAX_CAPTURE_BYTES = 900_000;

/// Runs inside the page. It must be self-contained: executeScript serialises the
/// function, so it cannot close over anything from this worker.
function extractPage() {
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
  const description = meta("og:description") || meta("description");
  const url = location.href;

  const source = document.body ? document.body.cloneNode(true) : null;
  if (!source) {
    return { title, description, url, text: "" };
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

  return { title, description, url, text };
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

async function getSettings() {
  const stored = await chrome.storage.local.get(SETTINGS_KEY);
  const raw = stored[SETTINGS_KEY] || {};
  return {
    serverUrl: String(raw.serverUrl || DEFAULT_SETTINGS.serverUrl)
      .trim()
      .replace(/\/+$/, ""),
    token: String(raw.token || "").trim(),
  };
}

function originPattern(serverUrl) {
  try {
    const url = new URL(serverUrl);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return `${url.origin}/*`;
  } catch (_) {
    return null;
  }
}

async function hasHostPermission(serverUrl) {
  const pattern = originPattern(serverUrl);
  if (!pattern) return false;
  try {
    return await chrome.permissions.contains({ origins: [pattern] });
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

async function readTab(tabId, mode) {
  if (!Number.isInteger(tabId)) {
    throw new Error("No active tab.");
  }
  let results;
  try {
    results = await chrome.scripting.executeScript({
      target: { tabId },
      func: mode === "selection" ? extractSelection : extractPage,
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

async function preview(tabId) {
  const settings = await getSettings();
  const page = await readTab(tabId, "page");
  const text = cleanText(page.text);
  const fitted = fitUtf8(text, MAX_CAPTURE_BYTES);
  const selection = await readTab(tabId, "selection");
  return {
    configured: Boolean(originPattern(settings.serverUrl)),
    hasPermission: await hasHostPermission(settings.serverUrl),
    tokenSet: Boolean(settings.token),
    serverUrl: settings.serverUrl,
    title: page.title || "",
    url: page.url || "",
    chars: text.length,
    bytes: new TextEncoder().encode(text).length,
    truncated: fitted.truncated,
    preview: text.slice(0, 600),
    selectionChars: cleanText(selection.text).length,
  };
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

async function capture(tabId, mode) {
  const settings = await getSettings();
  if (!originPattern(settings.serverUrl)) {
    throw new Error("Set a valid mem2 server URL in the extension options.");
  }

  const page = await readTab(tabId, mode);
  const text = cleanText(page.text);
  if (!text) {
    throw new Error(
      mode === "selection"
        ? "Nothing is selected on this page."
        : "This page has no readable text.",
    );
  }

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

  const result = await postCapture(settings, payload);
  return { ...result, truncated: fitted.truncated, mode };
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
    const result = await capture(tabId, mode);
    await flashBadge(tabId, result.status === "created" ? "✓" : "↻", true);
    return result;
  } catch (error) {
    await flashBadge(tabId, "!", false);
    throw error;
  }
}

async function handleMessage(message) {
  if (message.type === "status") {
    const settings = await getSettings();
    return {
      ok: true,
      serverUrl: settings.serverUrl,
      configured: Boolean(originPattern(settings.serverUrl)),
      hasPermission: await hasHostPermission(settings.serverUrl),
      tokenSet: Boolean(settings.token),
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
