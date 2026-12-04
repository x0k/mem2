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
let currentPage = null;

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
  $("highlight").disabled = value || pageChars === 0;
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

function timeUntil(at) {
  if (!at) return "";
  const seconds = Math.max(0, Math.round((at - Date.now()) / 1000));
  if (seconds < 60) return "in under a minute";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `in ${minutes}m`;
  const hours = Math.round(minutes / 60);
  return `in ${hours}h`;
}

function renderQueue(info) {
  const count = Number(info && info.count) || 0;
  $("queue-wrap").hidden = count === 0;
  if (!count) return;
  if (info.authBlocked) {
    $("queue").textContent = `${count} capture${
      count === 1 ? "" : "s"
    } waiting · ${
      info.authError || "API key revoked or invalid — open mem2 → Keys"
    }`;
    return;
  }
  const next = info.nextAt ? ` · next try ${timeUntil(info.nextAt)}` : "";
  $("queue").textContent = `${count} capture${
    count === 1 ? "" : "s"
  } waiting to sync${next}`;
}

function renderRule(page) {
  const rule = page && page.rule;
  if (!rule || !rule.host) {
    $("site-wrap").hidden = true;
    return;
  }
  $("site-wrap").hidden = false;

  let text;
  if (rule.blockedBy) {
    text = `blocked by “${rule.blockedBy}”`;
  } else if (rule.allowedBy) {
    text = `allowed by “${rule.allowedBy}”`;
  } else if (page.policy && page.policy.action === "manual") {
    text = `skipped by the “${page.policy.registry}” site registry`;
  } else if (rule.mode === "allowlist") {
    text = "not on the allowlist";
  } else {
    text = "eligible for automatic capture";
  }
  $("site-rule").textContent = `${rule.host}: ${text}.`;
}

function renderLast(last) {
  $("last-wrap").hidden = !last;
  if (!last) return;

  if (last.error) {
    $("last").textContent = `Failed ${timeAgo(last.at)}: ${last.error}`;
    $("last").className = "meta err";
    return;
  }

  const kind =
    last.mode === "auto"
      ? "Automatic"
      : last.mode === "retry"
        ? "Outbox"
        : last.mode === "highlights"
          ? "Highlights"
          : "Manual";
  const saved = last.queued
    ? "queued"
    : last.status === "updated"
      ? "updated"
      : "saved";
  const chunks =
    !last.queued && typeof last.chunks === "number"
      ? ` · ${last.chunks} chunk${last.chunks === 1 ? "" : "s"}`
      : "";
  const title = last.title ? ` · ${last.title}` : "";
  const suffix = last.queued ? " · waiting to sync" : "";
  $("last").textContent = `${kind} ${saved} ${timeAgo(last.at)}${title}${chunks}${suffix}`;
  $("last").className = "meta";
}

function autoLine(page) {
  if (!page.autoCapture) {
    return ["Automatic capture is off.", "off"];
  }
  if (!page.auto.allowed) {
    return [`Automatic capture skips this page: ${page.auto.reason}.`, "off"];
  }
  if (page.seen) {
    return ["Already captured in the current recapture window.", "ok"];
  }
  if (page.quality && !page.quality.ok) {
    return [`Automatic capture skips this page: ${page.quality.reason}.`, "off"];
  }
  if (page.skip) {
    return [
      `Automatic capture skipped this page: ${page.skip.reason}.`,
      "off",
    ];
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
    if (result.queued) {
      setResult(
        "Saved to the outbox — it will sync when the server is reachable.",
        "ok",
      );
    } else {
      const saved = result.status === "updated" ? "Updated" : "Saved";
      const chunks = `${result.chunk_count} chunk${
        result.chunk_count === 1 ? "" : "s"
      }`;
      const truncated = result.truncated
        ? " · truncated to fit the body limit"
        : "";
      setResult(`${saved} · ${chunks}${truncated}`, "ok");
    }
    $("open-wrap").hidden = false;

    try {
      const status = await send({ type: "status" });
      renderLast(status.last);
      renderQueue(status);
    } catch (_) {
      // The capture succeeded; a failure to refresh the summary is harmless.
    }
  } catch (error) {
    setResult(String(error.message || error), "err");
  } finally {
    setBusy(false);
  }
}

async function runHighlight() {
  if (busy) return;
  setBusy(true);
  try {
    await send({ type: "highlight", tabId });
    window.close();
  } catch (error) {
    setResult(String(error.message || error), "err");
    setBusy(false);
  }
}

function renderPreview(page) {
  currentPage = page;
  pageChars = page.chars || 0;
  $("title").textContent = page.title || "Untitled page";
  $("url").textContent = page.url || "";
  $("url").title = page.url || "";

  let detail = `${page.chars.toLocaleString()} characters`;
  if (page.quality) {
    detail += page.quality.ok ? " · readable" : " · low quality";
  }
  if (page.youtube) {
    const language = page.youtube.language
      ? `: ${page.youtube.language}${page.youtube.automatic ? " (auto)" : ""}`
      : "";
    detail += page.youtube.transcript
      ? ` · transcript${language}`
      : ` · no transcript${page.youtube.error ? ` (${page.youtube.error})` : ""}`;
  }
  if (page.truncated) detail += " · will be truncated";
  $("size").textContent = detail;
  $("preview").textContent = page.preview || "(no readable text)";

  const [line, kind] = autoLine(page);
  setAuto(line, kind);
  renderRule(page);
  renderQueue(page.queue);
  renderLast(page.last);

  const selectionChars = page.selectionChars || 0;
  const selectionButton = $("capture-selection");
  selectionButton.dataset.chars = String(selectionChars);
  selectionButton.textContent = selectionChars
    ? `Save selection (${selectionChars.toLocaleString()})`
    : "Save selection";
  selectionButton.disabled = selectionChars === 0;

  $("capture-page").disabled = pageChars === 0;
  $("highlight").disabled = pageChars === 0;
  if (pageChars === 0) {
    setResult("This page has no readable text.", "err");
  }
}

async function setRule(action) {
  if (busy || tabId === null) return;
  setBusy(true);
  try {
    const response = await send({ type: "site-rule", tabId, action });
    if (currentPage) {
      currentPage.auto = response.verdict;
      currentPage.policy = response.policy;
      currentPage.rule = response.rule;
      renderPreview(currentPage);
    }
    const allowed = Boolean(response.verdict && response.verdict.allowed);
    const worked = action === "block" ? !allowed : allowed;
    if (worked) {
      setResult(
        action === "block"
          ? "This site will not be captured automatically."
          : "This site will be captured automatically.",
        "ok",
      );
    } else {
      setResult(
        `Rule saved, but automatic capture still skips this page: ${
          response.verdict.reason || "not eligible"
        }.`,
        "err",
      );
    }
  } catch (error) {
    setResult(String(error.message || error), "err");
  } finally {
    setBusy(false);
  }
}

async function drainOutbox() {
  if (busy) return;
  setBusy(true);
  setResult("Retrying queued captures…", "");
  try {
    const response = await send({ type: "queue-drain" });
    renderQueue(response);
    if (response.authBlocked) {
      setResult(
        response.authError ||
          "API key revoked or invalid — open mem2 → Keys and save a new one.",
        "err",
      );
    } else {
      setResult(
        response.drained
          ? `Synced ${response.drained} queued capture${
              response.drained === 1 ? "" : "s"
            }.`
          : "Nothing could be synced yet; it will retry automatically.",
        response.drained ? "ok" : "",
      );
    }
    if (response.drained) {
      try {
        const status = await send({ type: "status" });
        renderLast(status.last);
      } catch (_) {
        // The sync succeeded; a stale summary is harmless.
      }
    }
  } catch (error) {
    setResult(String(error.message || error), "err");
  } finally {
    setBusy(false);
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
  $("keys").addEventListener("click", (event) => {
    event.preventDefault();
    if (serverUrl) chrome.tabs.create({ url: `${serverUrl}/keys` });
  });
  $("capture-page").addEventListener("click", () => run("page"));
  $("capture-selection").addEventListener("click", () => run("selection"));
  $("highlight").addEventListener("click", () => runHighlight());
  $("allow-site").addEventListener("click", () => setRule("allow"));
  $("block-site").addEventListener("click", () => setRule("block"));
  $("queue-retry").addEventListener("click", (event) => {
    event.preventDefault();
    drainOutbox();
  });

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
  renderQueue(status);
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
  if (status.authBlocked) {
    setStatus(
      status.authError ||
        "API key revoked or invalid — open mem2 → Keys and save a new one.",
      "err",
    );
  } else if (status.apiKeySet) {
    setStatus(
      `Connected to ${serverUrl} · automatic capture ${
        status.autoCapture ? "on" : "off"
      }`,
      "ok",
    );
  } else {
    setStatus(
      "No API key set. Create one in mem2 → Keys, then add it in Settings.",
      "err",
    );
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
