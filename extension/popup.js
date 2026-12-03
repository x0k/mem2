// Popup: show what will be captured, then ask the worker to do the POST.
// All extraction and networking lives in background.js, so the popup and the
// context-menu path cannot drift apart.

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

async function run(mode) {
  if (busy) return;
  setBusy(true);
  setResult(mode === "page" ? "Saving page…" : "Saving selection…", "");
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
    setStatus("Access to this server is not granted. Open Settings.", "err");
    return;
  }
  if (!status.tokenSet) {
    setStatus("No token set. Add MEM2_TOKEN in Settings.", "err");
    return;
  }
  setStatus(`Connected to ${serverUrl}`, "ok");

  let page;
  try {
    const response = await send({ type: "preview", tabId });
    page = response.preview;
  } catch (error) {
    setStatus("This page cannot be read by the extension.", "err");
    setResult(String(error.message || error), "err");
    return;
  }
  renderPreview(page);
}

init().catch((error) => {
  setStatus(String(error.message || error), "err");
});
