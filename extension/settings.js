// Shared settings, filtering and small storage helpers.
//
// Imported by background.js (as a module) and options.js. The extraction function
// in background.js deliberately does not import anything: it is serialised into
// the page by chrome.scripting.

export const SETTINGS_KEY = "mem2.settings";
export const LAST_KEY = "mem2.last";
export const SEEN_KEY = "mem2.seen";

export const DEFAULT_SETTINGS = {
  serverUrl: "http://127.0.0.1:8799",
  token: "",
  // Automatic capture is the point of the collector. It stays idle until a token
  // is set, and a blocklist protects the obvious sensitive sites by default.
  autoCapture: true,
  mode: "all", // "all" (everything except the blocklist) or "allowlist"
  allowlist: [],
  blocklist: [
    "mail.google.com",
    "accounts.google.com",
    "outlook.office.com",
    "outlook.live.com",
    "web.whatsapp.com",
    "web.telegram.org",
    "discord.com",
    "app.slack.com",
  ],
  // Pages shorter than this are not captured automatically. 0 disables the check.
  minChars: 500,
  // Give client-rendered pages a moment to settle before extracting.
  delaySeconds: 2,
  // Do not auto-capture the same URL again within this window. 0 means once per
  // browser session; the server also dedupes unchanged content.
  recaptureMinutes: 60,
};

export async function getSettings() {
  const stored = await chrome.storage.local.get(SETTINGS_KEY);
  const raw = stored[SETTINGS_KEY] || {};
  const merged = { ...DEFAULT_SETTINGS, ...raw };

  const int = (value, fallback, min, max) => {
    const number = Number(value);
    return Number.isFinite(number)
      ? Math.min(max, Math.max(min, Math.round(number)))
      : fallback;
  };
  const list = (value) =>
    Array.isArray(value)
      ? value.map((v) => String(v).trim()).filter(Boolean)
      : [];

  return {
    serverUrl: String(merged.serverUrl || "")
      .trim()
      .replace(/\/+$/, ""),
    token: String(merged.token || "").trim(),
    autoCapture: Boolean(merged.autoCapture),
    mode: merged.mode === "allowlist" ? "allowlist" : "all",
    allowlist: list(merged.allowlist),
    blocklist: list(merged.blocklist),
    minChars: int(merged.minChars, DEFAULT_SETTINGS.minChars, 0, 1_000_000),
    delaySeconds: int(merged.delaySeconds, DEFAULT_SETTINGS.delaySeconds, 0, 15),
    recaptureMinutes: int(
      merged.recaptureMinutes,
      DEFAULT_SETTINGS.recaptureMinutes,
      0,
      10_080,
    ),
  };
}

export async function saveSettings(settings) {
  await chrome.storage.local.set({ [SETTINGS_KEY]: settings });
}

export function parseUrl(raw) {
  try {
    const url = new URL(String(raw || ""));
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return url;
  } catch (_) {
    return null;
  }
}

/// Canonical key for the "already captured" map: no fragment, otherwise as-is.
export function normalizedUrl(raw) {
  const url = parseUrl(raw);
  if (!url) return "";
  url.hash = "";
  return url.href;
}

export function isPrivateHost(hostname) {
  const host = String(hostname || "")
    .toLowerCase()
    .replace(/^\[|\]$/g, "");
  if (
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local")
  ) {
    return true;
  }
  if (host === "::1" || host === "0.0.0.0") return true;
  if (/^(fc|fd|fe8|fe9|fea|feb)[0-9a-f]*:/.test(host)) return true;

  const v4 = host.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (!v4) return false;
  const a = Number(v4[1]);
  const b = Number(v4[2]);
  if ([a, b, Number(v4[3]), Number(v4[4])].some((n) => n > 255)) return false;
  return (
    a === 10 ||
    a === 127 ||
    (a === 169 && b === 254) ||
    (a === 192 && b === 168) ||
    (a === 172 && b >= 16 && b <= 31)
  );
}

/// A pattern is either a bare domain (`example.com`, matching that host and its
/// subdomains) or a URL glob (`https://example.com/docs/*`, `*://*.example.com/*`).
export function compilePattern(pattern) {
  const raw = String(pattern || "").trim();
  if (!raw) return null;

  if (!raw.includes("/") && !raw.includes("*") && !raw.includes("?")) {
    const host = raw.toLowerCase();
    return (url) => {
      const target = parseUrl(url);
      if (!target) return false;
      const targetHost = target.hostname.toLowerCase();
      return targetHost === host || targetHost.endsWith(`.${host}`);
    };
  }

  let glob = raw;
  if (!glob.includes("://")) glob = `*://${glob}`;
  const escaped = glob
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*/g, ".*")
    .replace(/\?/g, ".");
  let expression;
  try {
    expression = new RegExp(`^${escaped}$`, "i");
  } catch (_) {
    return null;
  }
  return (url) => expression.test(url);
}

export function matchingPattern(list, url) {
  for (const pattern of list) {
    const test = compilePattern(pattern);
    if (test && test(url)) return pattern;
  }
  return null;
}

/// Decides whether a URL is eligible for automatic capture. The manual button
/// bypasses this on purpose; filters govern the unattended path only.
export function evaluate(settings, rawUrl) {
  if (!settings.autoCapture) {
    return { allowed: false, reason: "auto-capture is off" };
  }
  const url = parseUrl(rawUrl);
  if (!url) {
    return { allowed: false, reason: "not an http(s) page" };
  }
  if (isPrivateHost(url.hostname)) {
    return { allowed: false, reason: "local or private address" };
  }

  const server = parseUrl(settings.serverUrl);
  if (server && url.origin === server.origin) {
    return { allowed: false, reason: "the mem2 server itself" };
  }

  const blocked = matchingPattern(settings.blocklist, url.href);
  if (blocked) {
    return { allowed: false, reason: `blocked by ${blocked}` };
  }

  if (settings.mode === "allowlist") {
    if (!settings.allowlist.length) {
      return { allowed: false, reason: "the allowlist is empty" };
    }
    const allowed = matchingPattern(settings.allowlist, url.href);
    if (!allowed) {
      return { allowed: false, reason: "not on the allowlist" };
    }
  }

  return { allowed: true, reason: "" };
}

// chrome.storage.session clears when the browser closes, which is exactly the
// lifetime we want for "already captured in this session".
const memorySeen = new Map();

async function readSeen() {
  try {
    const stored = await chrome.storage.session.get(SEEN_KEY);
    if (stored[SEEN_KEY] && typeof stored[SEEN_KEY] === "object") {
      return stored[SEEN_KEY];
    }
  } catch (_) {
    // Older Chrome or no session storage: fall back to the in-memory map.
  }
  return Object.fromEntries(memorySeen);
}

async function writeSeen(seen) {
  try {
    await chrome.storage.session.set({ [SEEN_KEY]: seen });
  } catch (_) {
    // Fall through to memory.
  }
  memorySeen.clear();
  for (const [key, value] of Object.entries(seen)) memorySeen.set(key, value);
}

export async function seenRecently(url, minutes) {
  if (!url) return false;
  const seen = await readSeen();
  const at = seen[url];
  if (!at) return false;
  if (minutes <= 0) return true;
  return Date.now() - at < minutes * 60_000;
}

export async function markSeen(url) {
  if (!url) return;
  const seen = await readSeen();
  seen[url] = Date.now();
  const pruned = Object.fromEntries(
    Object.entries(seen)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 500),
  );
  await writeSeen(pruned);
}

export async function recordLast(entry) {
  try {
    await chrome.storage.local.set({ [LAST_KEY]: { ...entry, at: Date.now() } });
  } catch (_) {
    // Last-capture feedback is optional.
  }
}

export async function readLast() {
  try {
    const stored = await chrome.storage.local.get(LAST_KEY);
    const last = stored[LAST_KEY];
    return last && typeof last === "object" ? last : null;
  } catch (_) {
    return null;
  }
}
