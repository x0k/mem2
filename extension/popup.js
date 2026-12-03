// Popup: show whether this page is captured automatically, preview the text,
// and let a manual capture override the filters.
//
// All extraction and networking lives in background.js, so the popup, the
// context menu and the automatic path cannot drift apart.

"use strict";

const $ = (id) => document.getElementById(id);

let tabId = null;
let serverUrl = "";
let pageChars = 0;
let busy = false;

function send(message) {
  return new Promise((resolve, reject) => {
    chrome.runtime.sendMessage(message, (response) => {
      const error = chrome.runtime.lastError;
      if (error) {
        reject(new Error(error.message));
      } else if (!response) {
        reject(new Error("The extension worker did not answer."));
      } else if (!response.ok) {
        reject(new Error(response.error || "request failed"));
      } else {
        resolve(response);
      }
    });
  });
}

function setResult(text, kind) {
  const line = $("result");
  line.textContent = text || "";
  line.className = `status ${kind || ""}`;
}

function setBusy(value) {
  busy = value;
  $("capture-page").disabled = value || pageChars === 0;
  $("capture-selection").disabled =
    value || $("capture-selection").dataset.chars === "0";
}

function setStatus(text, kind) {
  const line = $("status");
  line.textContent = text;
  line.className = `meta ${kind || ""}`;
}

function setAuto(text, kind) {
  const line = $("auto");
  line.textContent = text;
  line.className = `auto ${kind || ""}`;
}

function timeAgo(at) {
  if (!at) return "";
  const seconds = Math.max(0, Math.round((Date.now() - at) / 1000));
  if (seconds < 60) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  return `${Math.round(hours / 24)}d ago`;
}

function renderLast(last) {
  $("last-wrap").hidden = !last;
  if (!last) return;

  if (last.error) {
    $("last").textContent = `Failed ${timeAgo(last.at)}: ${last.error}`;
    $("last").className = "meta err";
    return;
  }

  const saved = last.status === "updated" ? "Updated" : "Saved";
  const kind = last.mode === "auto" ? "Automatic" : "Manual";
  const chunks =
    typeof last.chunks === "number"
      ? ` · ${last.chunks} chunk${last.chunks === 1 ? "" : "s"}`
      : "";
  const title = last.title ? ` · ${last.title}` : "";
  $("last").textContent = `${kind} ${saved.toLowerCase()} ${timeAgo(last.at)}${title}${chunks}`;
  $("last").className = "meta";
}

function autoLine(page) {
  if (!page.autoCapture) {
    return ["Automatic capture is off.", "off"];
  }
  if (!page.auto.allowed) {
    return [`Automatic capture skips this page: ${page.auto.reason}.`, "off"];
  }
  if (page.minChars > 0 && page.chars < page.minChars) {
    return [
      `Automatic capture skips short pages (${page.chars} < ${page.minChars} characters).`,
      "off",
    ];
  }
  if (page.seen) {
    return ["Already captured in the current recapture window.", "ok"];
  }
  return ["Automatic capture is on and this page qualifies.", "ok"];
}

async function run(mode) {
  if (busy) return;
  setBusy(true);
  setResult(mode === "page" ? "Capturing page…" : "Saving selection…", "");
  try {
    const response = await send({ type: "capture", tabId, mode });
    const result = response.result;
    const saved = result.status === "updated" ? "Updated" : "Saved";
    const chunks = `${result.chunk_count} chunk${
      result.chunk_count === 1 ? "" : "s"
    }`;
    const truncated = result.truncated ? " · truncated to fit the body limit" : "";
    setResult(`${saved} · ${chunks}${truncated}`, "ok");
    $("open-wrap").hidden = false;

    try {
      const status = await send({ type: "status" });
      renderLast(status.last);
    } catch (_) {
      // The capture succeeded; a failure to refresh the summary is harmless.
    }
  } catch (error) {
    setResult(String(error.message || error), "err");
  } finally {
    setBusy(false);
  }
}

function renderPreview(page) {
  pageChars = page.chars || 0;
  $("title").textContent = page.title || "Untitled page";
  $("url").textContent = page.url || "";
  $("url").title = page.url || "";
  $("size").textContent = `${page.chars.toLocaleString()} characters${
    page.truncated ? " · will be truncated" : ""
  }`;
  $("preview").textContent = page.preview || "(no readable text)";

  const [line, kind] = autoLine(page);
  setAuto(line, kind);
  renderLast(page.last);

  const selectionChars = page.selectionChars || 0;
  const selectionButton = $("capture-selection");
  selectionButton.dataset.chars = String(selectionChars);
  selectionButton.textContent = selectionChars
    ? `Save selection (${selectionChars.toLocaleString()})`
    : "Save selection";
  selectionButton.disabled = selectionChars === 0;

  $("capture-page").disabled = pageChars === 0;
  if (pageChars === 0) {
    setResult("This page has no readable text.", "err");
  }
}

async function init() {
  $("settings").addEventListener("click", (event) => {
    event.preventDefault();
    chrome.runtime.openOptionsPage();
  });
  $("open").addEventListener("click", (event) => {
    event.preventDefault();
    if (serverUrl) chrome.tabs.create({ url: serverUrl });
  });
  $("capture-page").addEventListener("click", () => run("page"));
  $("capture-selection").addEventListener("click", () => run("selection"));

  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  tabId = tab && Number.isInteger(tab.id) ? tab.id : null;
  if (tabId === null) {
    setStatus("No active tab.", "err");
    setResult("Open a normal web page and try again.", "err");
    return;
  }

  let status;
  try {
    status = await send({ type: "status" });
  } catch (error) {
    setStatus(String(error.message || error), "err");
    return;
  }

  serverUrl = status.serverUrl || "";
  if (!status.configured) {
    setStatus("Set the mem2 server URL in Settings first.", "err");
    return;
  }
  if (!status.hasPermission) {
    setStatus(
      "The extension has no access to web pages. Check its site access.",
      "err",
    );
    setResult("Allow access on http(s) pages and reopen this popup.", "err");
    renderLast(status.last);
    return;
  }
  if (status.tokenSet) {
    setStatus(
      `Connected to ${serverUrl} · automatic capture ${
        status.autoCapture ? "on" : "off"
      }`,
      "ok",
    );
  } else {
    setStatus("No token set. Add MEM2_TOKEN in Settings.", "err");
  }
  $("open-wrap").hidden = false;

  let page;
  try {
    const response = await send({ type: "preview", tabId });
    page = response.preview;
  } catch (error) {
    setStatus("This page cannot be read by the extension.", "err");
    setResult(String(error.message || error), "err");
    renderLast(status.last);
    return;
  }
  renderPreview(page);
}

init().catch((error) => {
  setStatus(String(error.message || error), "err");
});
