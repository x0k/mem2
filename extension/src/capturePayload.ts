// Capture payload construction: the pure helpers that turn an extracted page
// or selection into the JSON posted to the server. Extracted from
// background.ts so they can be unit-tested without loading the service
// worker (whose bundle must not carry exports).

import type { SelectionInfo } from "./adapters/generic";
import { qualitySummary } from "./quality";
import { normalizedUrl } from "./settings";
import type { CapturePayload, PageDocument } from "./types";

// Leave room for the JSON envelope under the server's 1 MiB default body limit.
export const MAX_CAPTURE_BYTES = 900_000;

export function cleanText(text: unknown): string {
  return String(text || "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/// Cuts a string to a UTF-8 byte budget without splitting a code point.
export function fitUtf8(text: string, limit: number): { text: string; truncated: boolean } {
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

export function payloadFor(
  page: PageDocument,
  mode: "page" | "selection",
  text: string,
): { payload: CapturePayload; truncated: boolean } {
  // Selection captures omit the URL and identity fields: they are
  // content-addressed by body, so they cannot replace the full-page document.
  // The source URL goes in the body instead, where it is searchable. A
  // pathological URL must not eat the whole body budget.
  const suffix = mode === "selection" && page.url ? `\n\nSource: ${page.url.slice(0, 2_000)}` : "";
  const reserve = new TextEncoder().encode(suffix).length;
  const fitted = fitUtf8(text, Math.max(1_000, MAX_CAPTURE_BYTES - reserve));
  const payload: CapturePayload = {
    body: fitted.text + suffix,
    source_type: mode === "selection" ? "note" : page.sourceType || "web",
  };
  if (page.title) {
    payload.title = mode === "selection" ? `${page.title} — selection` : page.title;
  }
  if (mode === "page") {
    // The retention graph's readability node branches on these numbers later,
    // on the server. They describe the stored body only, so chars counts the
    // fitted (possibly truncated) text, not the pre-truncation page text. The
    // selection suffix above never applies to page captures.
    payload.quality = qualitySummary(page, fitted.text);
    const url = page.url;
    if (url) {
      payload.url = url;
      // Identity is explicit now: the server no longer canonicalises or
      // dedupes by URL. The visited page URL, canonicalised by the shared
      // `urlcanon` crate, is the key, so re-capturing the same page updates it
      // instead of creating a second document. A page with an invalid URL falls
      // back to content addressing.
      payload.external_id = normalizedUrl(url) || url;
    }
  }
  return { payload, truncated: fitted.truncated };
}

/// The bucket keys a capture attempt suppresses: the tab URL it started from
/// and the extracted page URL. They differ for YouTube, where the tab may be
/// youtu.be//shorts/ but the adapter reports the canonical watch URL, and the
/// pipeline's seen check consults both forms.
export function captureKeys(key: string, pageUrl: string | undefined): string[] {
  const pageKey = normalizedUrl(pageUrl);
  return pageKey && pageKey !== key ? [key, pageKey] : [key];
}

export function selectionDocument(selection: SelectionInfo): PageDocument {
  return {
    adapter: "selection",
    trusted: true,
    title: selection.title || "",
    url: selection.url || "",
    sourceType: "note",
    text: selection.text || "",
    quality: { root: "selection", linkDensity: 0, paragraphs: 0 },
    warnings: [],
  };
}

/// The two URLPatterns a quick rule writes: the host itself and its subdomains.
export function hostRulesFor(host: string): string[] {
  return [`*://${host}/*`, `*://*.${host}/*`];
}
