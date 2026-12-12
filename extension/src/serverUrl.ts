// URL parsing/normalisation shared by the worker (background/settings)
// and the options page. Deliberately free of Paraglide messages so the
// service worker can import it: localized callers (Options' server
// field) map the problem kinds below to their own messages.

/** Parse an absolute http(s) URL; anything else (incl. junk) is null. */
export function parseUrl(raw: unknown): URL | null {
  try {
    const url = new URL(String(raw || ""));
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return url;
  } catch (_) {
    return null;
  }
}

/** Lowercase a hostname and strip IPv6 brackets, for comparisons. */
export function normalizeHostname(hostname: string): string {
  return String(hostname || "")
    .toLowerCase()
    .replace(/^\[|\]$/g, "");
}

/**
 * True for the documented local-dev loopback forms. Deliberately
 * narrower than `isPrivateHost` (settings.ts): plain-http to a LAN
 * address still sends the API key in clear text, so only loopback is
 * exempt from the insecure-server hint.
 */
export function isLoopbackHost(hostname: string): boolean {
  const host = normalizeHostname(hostname);
  return host === "localhost" || host === "127.0.0.1" || host === "::1";
}

export type ServerOriginProblem = "empty" | "invalid" | "scheme" | "base-only" | "origin-only";

export type ServerOriginResult =
  | { origin: string }
  | { problem: ServerOriginProblem; cause?: unknown };

/**
 * Parse and normalise a configured server URL to its origin. mem2
 * serves its API at the root, so credentials/query/hash and any path
 * prefix are rejected rather than silently producing /base/capture.
 */
export function parseServerOrigin(raw: unknown): ServerOriginResult {
  const text = String(raw || "")
    .trim()
    .replace(/\/+$/, "");
  if (!text) return { problem: "empty" };
  let url: URL;
  try {
    url = new URL(text);
  } catch (error) {
    return { problem: "invalid", cause: error };
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return { problem: "scheme" };
  if (url.username || url.password || url.search || url.hash) return { problem: "base-only" };
  if (url.pathname !== "/" && url.pathname !== "") return { problem: "origin-only" };
  return { origin: url.origin };
}

/**
 * A bare host for the user's own site rules. Stripping `www.` makes
 * the rule cover the common alternate form too.
 */
export function siteHostFor(rawUrl: unknown): string {
  const url = parseUrl(rawUrl);
  if (!url) return "";
  return url.hostname.toLowerCase().replace(/^www\./, "");
}
