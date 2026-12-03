// Options: store the server URL and token, and ask for permission to just that
// origin. The optional_host_permissions in the manifest are deliberately broad so
// any self-hosted address works; this page narrows the request to one origin.

"use strict";

const SETTINGS_KEY = "mem2.settings";
const $ = (id) => document.getElementById(id);

function setStatus(text, kind) {
  const line = $("status");
  line.textContent = text;
  line.className = `status ${kind || ""}`;
}

/// Parses and normalises the entered URL, rejecting anything that is not a plain
/// http(s) base (credentials or a query in the base would be surprising).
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
    throw new Error("Use the base URL only; put credentials and paths elsewhere.");
  }
  return url.toString().replace(/\/+$/, "");
}

function patternFor(serverUrl) {
  return `${new URL(serverUrl).origin}/*`;
}

async function load() {
  const stored = await chrome.storage.local.get(SETTINGS_KEY);
  const settings = stored[SETTINGS_KEY] || {};
  $("server").value = settings.serverUrl || "http://127.0.0.1:8799";
  $("token").value = settings.token || "";
}

async function save() {
  let serverUrl;
  try {
    serverUrl = parseServer();
  } catch (error) {
    setStatus(String(error.message || error), "err");
    return;
  }

  const token = $("token").value.trim();
  if (!token) {
    setStatus("A token is required; mem2 refuses unauthenticated captures.", "err");
    return;
  }

  // Call permissions.request before the first await: Chrome requires a live user
  // gesture, and storage.set() may resolve in a later task.
  let granted = false;
  let permissionError = "";
  try {
    granted = await chrome.permissions.request({
      origins: [patternFor(serverUrl)],
    });
  } catch (error) {
    permissionError = String(error.message || error);
  }

  await chrome.storage.local.set({ [SETTINGS_KEY]: { serverUrl, token } });
  $("server").value = serverUrl;

  if (permissionError) {
    setStatus(`Saved, but Chrome could not request access: ${permissionError}`, "err");
  } else if (!granted) {
    setStatus(
      "Saved, but access was not granted; capture will fail until you allow it.",
      "err",
    );
  } else {
    setStatus("Saved. Access to the server is granted.", "ok");
  }
}

async function test() {
  let serverUrl;
  try {
    serverUrl = parseServer();
  } catch (error) {
    setStatus(String(error.message || error), "err");
    return;
  }

  try {
    // Again, first thing after the gesture. Requesting an origin that is already
    // granted resolves true without prompting.
    const granted = await chrome.permissions.request({
      origins: [patternFor(serverUrl)],
    });
    if (!granted) {
      setStatus("Access to the server was not granted.", "err");
      return;
    }
    setStatus("Checking…");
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
      } · ${health.embedding_model} (${health.embedding_dim} dims)`,
      "ok",
    );
  } catch (error) {
    setStatus(`Could not reach the server: ${error.message || error}`, "err");
  }
}

$("save").addEventListener("click", () => {
  save().catch((error) => setStatus(String(error.message || error), "err"));
});
$("test").addEventListener("click", () => {
  test().catch((error) => setStatus(String(error.message || error), "err"));
});

load().catch((error) => setStatus(String(error.message || error), "err"));
