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

export interface QualityResult {
  ok: boolean;
  reason: string;
  chars: number;
  root: string;
  density: number;
  paragraphs: number;
}

export function assessQuality(
  settings: { minChars: number },
  page: Pick<PageDocument, "trusted" | "quality">,
  text: string,
): QualityResult {
  const chars = String(text || "").length;
  const quality = page.quality || ({} as QualityInfo);
  const root = String(quality.root || "body");
  const density = Number(quality.linkDensity) || 0;
  const paragraphs = Number(quality.paragraphs) || 0;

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
  if (settings.minChars > 0 && chars < settings.minChars) {
    return {
      ok: false,
      reason: `short page (${chars} < ${settings.minChars} characters)`,
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (root === "body" && density > 0.55 && paragraphs < 6) {
    return {
      ok: false,
      reason: "mostly links (feed or app shell)",
      chars,
      root,
      density,
      paragraphs,
    };
  }
  if (root === "body" && paragraphs < 2 && chars < 1500) {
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

/// The compact numbers sent to `/decide`. No body text is included.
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
    link_density: Number(quality.linkDensity) || 0,
    paragraphs: Number(quality.paragraphs) || 0,
  };
}
