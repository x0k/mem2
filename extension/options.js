// Options: connection, automatic-capture filters, and a health check.
//
// Settings are stored with chrome.storage.local. Automatic capture is filtered
// in the browser, so this page is the only place where the rules live.

import {
  DEFAULT_SETTINGS,
  getSettings,
  saveSettings,
} from "./settings.js";

const $ = (id) => document.getElementById(id);

function setStatus(text, kind) {
  const line = $("status");
  line.textContent = text;
  line.className = `status ${kind || ""}`;
}

/// Parses and normalises the entered URL. mem2 serves its API at the root, so a
/// path prefix is rejected rather than silently producing /base/capture.
function parseServer() {
  const raw = $("server").value.trim().replace(/\/+$/, "");
  if (!raw) throw new Error("Enter the mem2 server URL.");
  let url;
  try {
    url = new URL(raw);
  } catch (_) {
    throw new Error("That is not a valid URL.");
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    throw new Error("The server URL must start with http:// or https://.");
  }
  if (url.username || url.password || url.search || url.hash) {
    throw new Error("Use the base URL only; no credentials, query or fragment.");
  }
  if (url.pathname !== "/" && url.pathname !== "") {
    throw new Error("Use the origin only: mem2 serves its API at the root.");
  }
  return url.origin;
}

/// One pattern per line; blank lines and # comments are ignored.
function parseList(value) {
  const seen = new Set();
  for (const line of String(value || "").split(/\r?\n/)) {
    const pattern = line.trim();
    if (!pattern || pattern.startsWith("#")) continue;
    if (/\s/.test(pattern)) {
      throw new Error(`Patterns cannot contain spaces: ${pattern}`);
    }
    seen.add(pattern);
  }
  return [...seen];
}

function numberField(id, min, max, fallback) {
  const raw = $(id).value.trim();
  if (!raw) return fallback;
  const number = Number(raw);
  if (!Number.isFinite(number)) {
    throw new Error(`${id} must be a number.`);
  }
  return Math.min(max, Math.max(min, Math.round(number)));
}

function collect() {
  const serverUrl = parseServer();
  return {
    serverUrl,
    token: $("token").value.trim(),
    autoCapture: $("auto").checked,
    mode: $("mode-allow").checked ? "allowlist" : "all",
    allowlist: parseList($("allowlist").value),
    blocklist: parseList($("blocklist").value),
    minChars: numberField("minChars", 0, 1_000_000, DEFAULT_SETTINGS.minChars),
    delaySeconds: numberField("delaySeconds", 0, 15, DEFAULT_SETTINGS.delaySeconds),
    recaptureMinutes: numberField(
      "recaptureMinutes",
      0,
      10_080,
      DEFAULT_SETTINGS.recaptureMinutes,
    ),
  };
}

function fill(settings) {
  $("server").value = settings.serverUrl || DEFAULT_SETTINGS.serverUrl;
  $("token").value = settings.token || "";
  $("auto").checked = settings.autoCapture;
  $("mode-all").checked = settings.mode !== "allowlist";
  $("mode-allow").checked = settings.mode === "allowlist";
  $("allowlist").value = (settings.allowlist || []).join("\n");
  $("blocklist").value = (settings.blocklist || []).join("\n");
  $("minChars").value = String(settings.minChars);
  $("delaySeconds").value = String(settings.delaySeconds);
  $("recaptureMinutes").value = String(settings.recaptureMinutes);
}

async function hostAccess() {
  try {
    return await chrome.permissions.contains({
      origins: ["http://*/*", "https://*/*"],
    });
  } catch (_) {
    return false;
  }
}

async function save() {
  let settings;
  try {
    settings = collect();
  } catch (error) {
    setStatus(String(error.message || error), "err");
    return;
  }

  await saveSettings(settings);
  // Reflect clamped values back into the form.
  fill(await getSettings());

  const notes = [];
  if (!settings.token) {
    notes.push("Automatic capture stays idle until a token is set.");
  }
  if (settings.mode === "allowlist" && !settings.allowlist.length) {
    notes.push("The allowlist is empty, so nothing will be captured automatically.");
  }
  if (!(await hostAccess())) {
    notes.push("Host access was not granted; enable site access for the extension.");
  }

  setStatus(
    notes.length ? `Saved. ${notes.join(" ")}` : "Saved.",
    notes.length ? "err" : "ok",
  );
}

async function test() {
  let serverUrl;
  try {
    serverUrl = parseServer();
  } catch (error) {
    setStatus(String(error.message || error), "err");
    return;
  }

  setStatus("Checking…");
  try {
    const response = await fetch(`${serverUrl}/health`);
    if (!response.ok) {
      throw new Error(`the server answered HTTP ${response.status}`);
    }
    const health = await response.json();
    const documents =
      health.counts && typeof health.counts.documents === "number"
        ? health.counts.documents
        : 0;
    setStatus(
      `Connected · schema v${health.schema_version} · ${documents} document${
        documents === 1 ? "" : "s"
      } · ${health.embedding_model} (${health.embedding_dim} dims)${
        health.token_required ? "" : " · server has no token"
      }`,
      "ok",
    );
  } catch (error) {
    setStatus(`Could not reach the server: ${error.message || error}`, "err");
  }
}

function resetFilters() {
  $("auto").checked = DEFAULT_SETTINGS.autoCapture;
  $("mode-all").checked = DEFAULT_SETTINGS.mode !== "allowlist";
  $("mode-allow").checked = DEFAULT_SETTINGS.mode === "allowlist";
  $("allowlist").value = DEFAULT_SETTINGS.allowlist.join("\n");
  $("blocklist").value = DEFAULT_SETTINGS.blocklist.join("\n");
  $("minChars").value = String(DEFAULT_SETTINGS.minChars);
  $("delaySeconds").value = String(DEFAULT_SETTINGS.delaySeconds);
  $("recaptureMinutes").value = String(DEFAULT_SETTINGS.recaptureMinutes);
  setStatus("Default filters restored; press Save to apply them.", "");
}

async function init() {
  $("version").textContent = `v${chrome.runtime.getManifest().version}`;

  $("save").addEventListener("click", () => {
    save().catch((error) => setStatus(String(error.message || error), "err"));
  });
  $("save-filters").addEventListener("click", () => {
    save().catch((error) => setStatus(String(error.message || error), "err"));
  });
  $("test").addEventListener("click", () => {
    test().catch((error) => setStatus(String(error.message || error), "err"));
  });
  $("reset").addEventListener("click", resetFilters);

  fill(await getSettings());
}

init().catch((error) => setStatus(String(error.message || error), "err"));
