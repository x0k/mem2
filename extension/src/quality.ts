// Readability gate for the generic extractor.
//
// Static policy catches known noise (social, streaming, webmail). This gate
// catches the rest of the app-shell problem without a domain list: a page that
// only produced navigation, cards or a login form is not worth storing, even if
// it has enough characters. Site-specific adapters are trusted and skip the gate.
//
// The thresholds are deliberately conservative. A false negative costs one manual
// capture; a false positive fills the archive with dashboard chrome.

import type { PageDocument, QualityInfo } from "./types";

export interface QualityThresholds {
  minChars: number;
  /** Paragraph floor for article-like content. Defaults to 2; 0 disables it. */
  minParagraphs?: number;
  /** Link density above which a body-rooted page is a feed. Defaults to 0.55; 1 disables it. */
  maxLinkDensity?: number;
}

export interface QualityResult {
  ok: boolean;
  reason: string;
  chars: number;
  root: string;
  density: number;
  paragraphs: number;
}

/** A body-rooted page below this many characters needs paragraphs to count. */
const ARTICLE_CHARS = 1500;

function finite(value: unknown, fallback: number): number {
  const number = Number(value);
  return Number.isFinite(number) ? number : fallback;
}

/** Link density is a ratio; the server rejects anything outside [0, 1]. */
function clampDensity(value: unknown): number {
  const number = Number(value);
  return Number.isFinite(number) ? Math.min(1, Math.max(0, number)) : 0;
}

export function assessQuality(
  settings: QualityThresholds,
  page: Pick<PageDocument, "trusted" | "quality">,
  text: string,
): QualityResult {
  const chars = String(text || "").length;
  const quality = page.quality || ({} as QualityInfo);
  const root = String(quality.root || "body");
  const density = clampDensity(quality.linkDensity);
  const paragraphs = Number(quality.paragraphs) || 0;
  const minChars = Math.max(0, finite(settings.minChars, 0));
  const minParagraphs = Math.max(0, Math.round(finite(settings.minParagraphs, 2)));
  const maxLinkDensity = Math.min(1, Math.max(0, finite(settings.maxLinkDensity, 0.55)));

  if (page.trusted) {
    return { ok: true, reason: "", chars, root, density, paragraphs };
  }
  if (chars === 0) {
    return {
      ok: false,
      reason: "no readable text",
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (quality.password) {
    return {
      ok: false,
      reason: "login or password form",
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (minChars > 0 && chars < minChars) {
    return {
      ok: false,
      reason: `short page (${chars} < ${minChars} characters)`,
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (root === "body" && maxLinkDensity < 1 && density > maxLinkDensity) {
    return {
      ok: false,
      reason: "mostly links (feed or app shell)",
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (root === "body" && minParagraphs > 0 && paragraphs < minParagraphs && chars < ARTICLE_CHARS) {
    return {
      ok: false,
      reason: "no article-like content",
      chars,
      root,
      density,
      paragraphs,
    };
  }
  return { ok: true, reason: "", chars, root, density, paragraphs };
}

/// The compact numbers sent to the decide route. No body text is included.
export function qualitySummary(
  page: Pick<PageDocument, "quality">,
  text: string,
): {
  root: string;
  chars: number;
  link_density: number;
  paragraphs: number;
} {
  const quality = page.quality || ({} as QualityInfo);
  return {
    root: String(quality.root || "body"),
    chars: String(text || "").length,
    link_density: clampDensity(quality.linkDensity),
    paragraphs: Number(quality.paragraphs) || 0,
  };
}
