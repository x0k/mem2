// Shared settings, filtering and small storage helpers.
//
// Imported by background.ts (as a module) and options.ts. The extraction
// functions in adapters/ deliberately do not import anything: they are
// serialised into the page by chrome.scripting.

import type {
  AuthBlock,
  LastCapture,
  Settings,
  SkipEntry,
  UrlPatternInput,
  UrlTest,
  Verdict,
} from "./types";

export const SETTINGS_KEY = "mem2.settings";
export const LAST_KEY = "mem2.last";
export const SEEN_KEY = "mem2.seen";
export const SKIP_KEY = "mem2.skips";
export const AUTH_BLOCK_KEY = "mem2.auth-block";

export const DEFAULT_SETTINGS: Settings = {
  serverUrl: "http://127.0.0.1:8799",
  apiKey: "",
  // Automatic capture is the point of the collector. It stays idle until an API
  // key is set, and a blocklist protects the obvious sensitive sites by default.
  autoCapture: true,
  mode: "all", // "all" (everything except the blocklist) or "allowlist"
  allowlist: [],
  // No bundled site list. Registries are uploaded by the user (see policy.ts);
  // the blocklist starts empty for the same reason.
  blocklist: [],
  // Pages shorter than this are not captured automatically. 0 disables the check.
  minChars: 500,
  // Ask the server's decision model about candidates that pass the local gates.
  // The server's MEM2_CAPTURE_DECISIONS still controls off/ambiguous/all; this
  // switch is the browser-side privacy opt-out.
  decisions: true,
  // Give client-rendered pages a moment to settle before extracting.
  delaySeconds: 2,
  // Do not auto-capture the same URL again within this window. 0 means once per
  // browser session; the server also dedupes unchanged content.
  recaptureMinutes: 60,
};

export async function getSettings(): Promise<Settings> {
  const stored = await chrome.storage.local.get(SETTINGS_KEY);
  const raw = (stored[SETTINGS_KEY] || {}) as Record<string, unknown>;
  const merged: Record<string, unknown> = { ...DEFAULT_SETTINGS, ...raw };
  const serverUrl = String(merged.serverUrl || "")
    .trim()
    .replace(/\/+$/, "");
  const apiKey = String(merged.apiKey || "").trim();
  // A changed key or server invalidates a stale "revoked" block, so the outbox
  // may retry against the new configuration.
  await clearAuthBlockIfChanged(apiKey, serverUrl);

  const int = (
    value: unknown,
    fallback: number,
    min: number,
    max: number,
  ): number => {
    const number = Number(value);
    return Number.isFinite(number)
      ? Math.min(max, Math.max(min, Math.round(number)))
      : fallback;
  };
  const list = (value: unknown): string[] =>
    Array.isArray(value)
      ? value.map((v) => String(v).trim()).filter(Boolean)
      : [];

  return {
    serverUrl,
    apiKey,
    autoCapture: Boolean(merged.autoCapture),
    mode: merged.mode === "allowlist" ? "allowlist" : "all",
    allowlist: list(merged.allowlist),
    blocklist: list(merged.blocklist),
    minChars: int(merged.minChars, DEFAULT_SETTINGS.minChars, 0, 1_000_000),
    decisions: merged.decisions !== false,
    delaySeconds: int(merged.delaySeconds, DEFAULT_SETTINGS.delaySeconds, 0, 15),
    recaptureMinutes: int(
      merged.recaptureMinutes,
      DEFAULT_SETTINGS.recaptureMinutes,
      0,
      10_080,
    ),
  };
}

export async function saveSettings(settings: Settings): Promise<void> {
  await chrome.storage.local.set({ [SETTINGS_KEY]: settings });
}

/// A stable, non-reversible fingerprint of a server and API key. It remembers
/// which credential the server rejected without keeping a second copy of the
/// key, and a new server URL is a different credential.
export async function keyFingerprint(
  key: string,
  serverUrl: string,
): Promise<string> {
  const bytes = new TextEncoder().encode(
    `${String(serverUrl || "").replace(/\/+$/, "")}\n${String(key || "")}`,
  );
  try {
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    return [...new Uint8Array(digest)]
      .map((byte) => byte.toString(16).padStart(2, "0"))
      .join("");
  } catch (_) {
    // Extension contexts have WebCrypto; the fallback only keeps the block
    // functional if a stripped-down browser ever lacks it.
    let hash = 0;
    for (const byte of bytes) hash = (hash * 31 + byte) >>> 0;
    return `fallback-${hash.toString(16)}`;
  }
}

export async function readAuthBlock(): Promise<AuthBlock | null> {
  try {
    const stored = await chrome.storage.local.get(AUTH_BLOCK_KEY);
    const block = stored[AUTH_BLOCK_KEY];
    if (!block || typeof block !== "object") return null;
    const value = block as Record<string, unknown>;
    return {
      fingerprint: String(value.fingerprint || ""),
      message: String(value.message || ""),
      at: Number(value.at) || 0,
    };
  } catch (_) {
    return null;
  }
}

/// Remembers that the server rejected this key. The outbox stays queued but
/// stops retrying until the key changes, so a revoked key cannot spin.
export async function blockAuth(
  key: string,
  serverUrl: string,
  message: string,
): Promise<void> {
  try {
    await chrome.storage.local.set({
      [AUTH_BLOCK_KEY]: {
        fingerprint: await keyFingerprint(key, serverUrl),
        message: String(message || "").slice(0, 240),
        at: Date.now(),
      },
    });
  } catch (_) {
    // A failed write only means retries continue; the next failure retries it.
  }
}

export async function clearAuthBlock(): Promise<void> {
  try {
    await chrome.storage.local.remove(AUTH_BLOCK_KEY);
  } catch (_) {
    // Best effort: a stale block clears on the next key change.
  }
}

/// The active block, or null when there is none or the configured key or
/// server changed.
export async function authBlocked(
  key: string,
  serverUrl: string,
): Promise<AuthBlock | null> {
  const block = await readAuthBlock();
  if (!block) return null;
  if (block.fingerprint !== (await keyFingerprint(key, serverUrl))) {
    await clearAuthBlock();
    return null;
  }
  return block;
}

async function clearAuthBlockIfChanged(
  key: string,
  serverUrl: string,
): Promise<void> {
  const block = await readAuthBlock();
  if (block && block.fingerprint !== (await keyFingerprint(key, serverUrl))) {
    await clearAuthBlock();
  }
}

export function parseUrl(raw: unknown): URL | null {
  try {
    const url = new URL(String(raw || ""));
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return url;
  } catch (_) {
    return null;
  }
}

/// Canonical key for the "already captured" map: no fragment, otherwise as-is.
export function normalizedUrl(raw: unknown): string {
  const url = parseUrl(raw);
  if (!url) return "";
  url.hash = "";
  return url.href;
}

export function isPrivateHost(hostname: string): boolean {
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

/// Compiles a URLPattern test. Strings must be full URLPattern patterns such as
/// `*://example.com/*`; objects are `URLPatternInit` dictionaries. There is no
/// bare-host shorthand: `{ hostname: "example.com" }` and
/// `{ hostname: "*.example.com" }` are separate patterns, as they are in
/// URLPattern itself.
export function compilePattern(pattern: unknown): UrlTest | null {
  const input = typeof pattern === "string" ? pattern.trim() : pattern;
  if (!input || (typeof input !== "string" && typeof input !== "object")) {
    return null;
  }
  try {
    const compiled = new URLPattern(input as UrlPatternInput);
    return (url: string) => compiled.test(url);
  } catch (_) {
    return null;
  }
}

/// A pattern as it should appear in a message. Objects would otherwise render as
/// `[object Object]`.
export function patternLabel(pattern: UrlPatternInput): string {
  return typeof pattern === "string" ? pattern : JSON.stringify(pattern);
}

export function matchingPattern(list: string[], url: string): string | null {
  for (const pattern of list) {
    const test = compilePattern(pattern);
    if (test && test(url)) return pattern;
  }
  return null;
}

/// Decides whether a URL is eligible for automatic capture. The manual button
/// bypasses this on purpose; filters govern the unattended path only.
export function evaluate(settings: Settings, rawUrl: unknown): Verdict {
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
    return { allowed: false, reason: `blocked by ${patternLabel(blocked)}` };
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
const memorySeen = new Map<string, number>();

async function readSeen(): Promise<Record<string, number>> {
  try {
    const stored = await chrome.storage.session.get(SEEN_KEY);
    const value = stored[SEEN_KEY];
    if (value && typeof value === "object") {
      return value as Record<string, number>;
    }
  } catch (_) {
    // Older Chrome or no session storage: fall back to the in-memory map.
  }
  return Object.fromEntries(memorySeen);
}

async function writeSeen(seen: Record<string, number>): Promise<void> {
  try {
    await chrome.storage.session.set({ [SEEN_KEY]: seen });
  } catch (_) {
    // Fall through to memory.
  }
  memorySeen.clear();
  for (const [key, value] of Object.entries(seen)) memorySeen.set(key, value);
}

export async function seenRecently(
  url: string,
  minutes: number,
): Promise<boolean> {
  if (!url) return false;
  const seen = await readSeen();
  const at = seen[url];
  if (!at) return false;
  if (minutes <= 0) return true;
  return Date.now() - at < minutes * 60_000;
}

export async function markSeen(url: string): Promise<void> {
  if (!url) return;
  const seen = await readSeen();
  seen[url] = Date.now();
  const pruned = Object.fromEntries(
    Object.entries(seen)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 500),
  );
  await writeSeen(pruned);
  await clearSkipped(url);
}

// The last automatic skip, per URL, so the popup can explain a page that looks
// readable but was not captured. This is session state, not a setting.
const memorySkips = new Map<string, SkipEntry>();

async function readSkips(): Promise<Record<string, SkipEntry>> {
  try {
    const stored = await chrome.storage.session.get(SKIP_KEY);
    const value = stored[SKIP_KEY];
    if (value && typeof value === "object") {
      return value as Record<string, SkipEntry>;
    }
  } catch (_) {
    // Fall back to memory.
  }
  return Object.fromEntries(memorySkips);
}

async function writeSkips(skips: Record<string, SkipEntry>): Promise<void> {
  try {
    await chrome.storage.session.set({ [SKIP_KEY]: skips });
  } catch (_) {
    // Fall through to memory.
  }
  memorySkips.clear();
  for (const [key, value] of Object.entries(skips)) memorySkips.set(key, value);
}

export async function markSkipped(url: string, reason: string): Promise<void> {
  if (!url) return;
  const skips = await readSkips();
  skips[url] = { at: Date.now(), reason: String(reason || "").slice(0, 160) };
  const pruned = Object.fromEntries(
    Object.entries(skips)
      .sort((a, b) => b[1].at - a[1].at)
      .slice(0, 300),
  );
  await writeSkips(pruned);
}

export async function readSkipped(url: string): Promise<SkipEntry | null> {
  if (!url) return null;
  const skips = await readSkips();
  const entry = skips[url];
  if (!entry) return null;
  if (Date.now() - entry.at > 24 * 60 * 60 * 1000) return null;
  return entry;
}

export async function clearSkipped(url: string): Promise<void> {
  if (!url) return;
  const skips = await readSkips();
  if (!(url in skips)) return;
  delete skips[url];
  await writeSkips(skips);
}

export async function recordLast(entry: Omit<LastCapture, "at">): Promise<void> {
  try {
    await chrome.storage.local.set({ [LAST_KEY]: { ...entry, at: Date.now() } });
  } catch (_) {
    // Last-capture feedback is optional.
  }
}

export async function readLast(): Promise<LastCapture | null> {
  try {
    const stored = await chrome.storage.local.get(LAST_KEY);
    const last = stored[LAST_KEY];
    return last && typeof last === "object" ? (last as LastCapture) : null;
  } catch (_) {
    return null;
  }
}
