// Options: connection, automatic-capture filters, and a health check.
//
// Settings are stored with chrome.storage.local. Automatic capture is filtered
// in the browser, so this page is the only place where the rules live.

import {
  DEFAULT_SETTINGS,
  compilePattern,
  getSettings,
  saveSettings,
} from "./settings.js";
import {
  MAX_REGISTRY_BYTES,
  parseStoredRegistry,
  readRegistries,
  registryFromFile,
  saveRegistries,
} from "./policy.js";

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

/// One URLPattern per line; blank lines and # comments are ignored.
function parseList(value) {
  const seen = new Set();
  for (const line of String(value || "").split(/\r?\n/)) {
    const pattern = line.trim();
    if (!pattern || pattern.startsWith("#")) continue;
    if (/\s/.test(pattern)) {
      throw new Error(`Patterns cannot contain spaces: ${pattern}`);
    }
    if (!compilePattern(pattern)) {
      throw new Error(
        `Not a usable URLPattern: ${pattern}. Use a full pattern such as *://example.com/*.`,
      );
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
    apiKey: $("apiKey").value.trim(),
    autoCapture: $("auto").checked,
    mode: $("mode-allow").checked ? "allowlist" : "all",
    allowlist: parseList($("allowlist").value),
    blocklist: parseList($("blocklist").value),
    minChars: numberField("minChars", 0, 1_000_000, DEFAULT_SETTINGS.minChars),
    decisions: $("decisions").checked,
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
  $("apiKey").value = settings.apiKey || "";
  $("auto").checked = settings.autoCapture;
  $("mode-all").checked = settings.mode !== "allowlist";
  $("mode-allow").checked = settings.mode === "allowlist";
  $("allowlist").value = (settings.allowlist || []).join("\n");
  $("blocklist").value = (settings.blocklist || []).join("\n");
  $("minChars").value = String(settings.minChars);
  $("decisions").checked = settings.decisions !== false;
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

  const previous = await getSettings();
  await saveSettings(settings);
  // Reflect clamped values back into the form. `getSettings` also clears an old
  // "revoked" block when the key changed.
  fill(await getSettings());

  if (settings.apiKey !== previous.apiKey) {
    // Re-arm the outbox after a key change so queued captures resume.
    chrome.runtime.sendMessage({ type: "queue-wake" }, () => {
      void chrome.runtime.lastError;
    });
  }

  const notes = [];
  if (!settings.apiKey) {
    notes.push("Automatic capture stays idle until an API key is set.");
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

  const apiKey = $("apiKey").value.trim();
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

    let credential = "no API key set";
    if (apiKey) {
      const meResponse = await fetch(`${serverUrl}/api/me`, {
        headers: { authorization: `Bearer ${apiKey}` },
      });
      if (meResponse.status === 401 || meResponse.status === 403) {
        throw new Error(
          "the API key was rejected — create a new one in mem2 → Keys",
        );
      }
      if (!meResponse.ok) {
        throw new Error(`the key check answered HTTP ${meResponse.status}`);
      }
      const me = await meResponse.json();
      const user = (me && me.user) || {};
      credential = `key for ${
        user.display_name || user.subject || "this user"
      }`;
    }

    setStatus(
      `Connected · schema v${health.schema_version} · ${documents} document${
        documents === 1 ? "" : "s"
      } · ${health.embedding_model} (${health.embedding_dim} dims) · ${
        health.auth_mode || "auth"
      } · ${credential}`,
      "ok",
    );
  } catch (error) {
    setStatus(`Connection check failed: ${error.message || error}`, "err");
  }
}

function resetFilters() {
  $("auto").checked = DEFAULT_SETTINGS.autoCapture;
  $("mode-all").checked = DEFAULT_SETTINGS.mode !== "allowlist";
  $("mode-allow").checked = DEFAULT_SETTINGS.mode === "allowlist";
  $("allowlist").value = DEFAULT_SETTINGS.allowlist.join("\n");
  $("blocklist").value = DEFAULT_SETTINGS.blocklist.join("\n");
  $("minChars").value = String(DEFAULT_SETTINGS.minChars);
  $("decisions").checked = DEFAULT_SETTINGS.decisions !== false;
  $("delaySeconds").value = String(DEFAULT_SETTINGS.delaySeconds);
  $("recaptureMinutes").value = String(DEFAULT_SETTINGS.recaptureMinutes);
  setStatus("Default filters restored; press Save to apply them.", "");
}

async function renderRegistries() {
  const registries = await readRegistries();
  const list = $("registries");
  list.textContent = "";
  for (const registry of registries) {
    const item = document.createElement("li");
    const label = document.createElement("span");
    label.textContent = `${registry.name} · ${
      registry.patterns.length
    } pattern${registry.patterns.length === 1 ? "" : "s"}`;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "secondary";
    remove.textContent = "Remove";
    remove.addEventListener("click", () => {
      removeRegistry(registry.id).catch((error) =>
        setStatus(String(error.message || error), "err"),
      );
    });
    item.append(label, remove);
    list.appendChild(item);
  }
  $("registry-empty").hidden = registries.length > 0;
}

async function removeRegistry(id) {
  const registries = (await readRegistries()).filter(
    (registry) => registry.id !== id,
  );
  await saveRegistries(registries);
  await renderRegistries();
  setStatus("Registry removed.", "ok");
}

async function uploadRegistry(file) {
  if (file.size > MAX_REGISTRY_BYTES) {
    throw new Error(
      `That file is larger than ${Math.round(
        MAX_REGISTRY_BYTES / 1024,
      )} KiB.`,
    );
  }
  let data;
  try {
    data = JSON.parse(await file.text());
  } catch (_) {
    throw new Error("That file is not valid JSON.");
  }
  const registry = registryFromFile(data, file.name);
  const existing = await readRegistries();
  // The name is the identity: uploading a corrected list with the same name
  // replaces the old one instead of stacking two sets of rules that may disagree.
  const key = (entry) => entry.name.trim().toLowerCase();
  const replaced = existing.find((entry) => key(entry) === key(registry));
  const next = replaced
    ? existing.map((entry) =>
        key(entry) === key(registry) ? { ...registry, id: entry.id } : entry,
      )
    : [registry, ...existing];
  await saveRegistries(next);
  await renderRegistries();
  setStatus(
    `${
      replaced ? "Replaced" : "Added"
    } “${registry.name}” · ${registry.patterns.length} pattern${
      registry.patterns.length === 1 ? "" : "s"
    }.`,
    "ok",
  );
}

async function exportSettings() {
  const [settings, registries] = await Promise.all([
    getSettings(),
    readRegistries(),
  ]);
  const data = {
    version: 2,
    exportedAt: new Date().toISOString(),
    settings: { ...settings, apiKey: "" },
    registries,
  };
  const blob = new Blob([JSON.stringify(data, null, 2)], {
    type: "application/json",
  });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `mem2-collector-${new Date().toISOString().slice(0, 10)}.json`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1_000);
  setStatus("Exported settings without the API key.", "ok");
}

async function importSettings(file) {
  let data;
  try {
    data = JSON.parse(await file.text());
  } catch (_) {
    throw new Error("That file is not valid JSON.");
  }
  const incoming = data && data.settings ? data.settings : data;
  if (!incoming || typeof incoming !== "object" || Array.isArray(incoming)) {
    throw new Error("That file does not contain settings.");
  }
  let registries = null;
  if (data && data.registries !== undefined) {
    if (!Array.isArray(data.registries)) {
      throw new Error("The registries field must be an array.");
    }
    registries = data.registries.map((entry) => {
      const parsed = parseStoredRegistry(entry);
      return {
        ...parsed,
        id: String(entry.id || crypto.randomUUID()),
        addedAt: Number(entry.addedAt) || Date.now(),
      };
    });
  }

  const current = await getSettings();
  // An API key is profile-specific; never replace the working one with a blank
  // or exported placeholder. Drop the legacy `token` name from old exports.
  const merged = { ...current, ...incoming, apiKey: current.apiKey };
  delete merged.token;
  await saveSettings(merged);
  if (registries) {
    await saveRegistries(registries);
    await renderRegistries();
  }
  fill(await getSettings());
  setStatus(
    registries
      ? `Imported settings and ${registries.length} site registr${
          registries.length === 1 ? "y" : "ies"
        }. Your API key was kept.`
      : "Imported settings. Your API key was kept.",
    "ok",
  );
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
  $("keys").addEventListener("click", () => {
    try {
      const serverUrl = parseServer();
      chrome.tabs.create({ url: `${serverUrl}/keys` }, () => {
        void chrome.runtime.lastError;
      });
    } catch (error) {
      setStatus(String(error.message || error), "err");
    }
  });
  $("reset").addEventListener("click", resetFilters);
  $("export").addEventListener("click", () => {
    exportSettings().catch((error) =>
      setStatus(String(error.message || error), "err"),
    );
  });
  $("import").addEventListener("click", () => $("import-file").click());
  $("import-file").addEventListener("change", (event) => {
    const file = event.target.files && event.target.files[0];
    event.target.value = "";
    if (!file) return;
    importSettings(file).catch((error) =>
      setStatus(String(error.message || error), "err"),
    );
  });
  $("registry-upload").addEventListener("click", () =>
    $("registry-file").click(),
  );
  $("registry-file").addEventListener("change", (event) => {
    const file = event.target.files && event.target.files[0];
    event.target.value = "";
    if (!file) return;
    uploadRegistry(file).catch((error) =>
      setStatus(String(error.message || error), "err"),
    );
  });

  fill(await getSettings());
  await renderRegistries();
}

init().catch((error) => setStatus(String(error.message || error), "err"));
