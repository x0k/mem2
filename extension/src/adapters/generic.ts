// Generic readable-page adapter.
//
// This is the fallback for every site without a specific adapter. It removes
// boilerplate, prefers `<main>` or the largest `<article>`, and reports enough
// quality numbers for the worker to reject app shells and feeds.

import type { Adapter } from "./types";

export interface GenericQuality {
  root: string;
  chars: number;
  linkDensity?: number;
  paragraphs?: number;
  password?: boolean;
}

export interface GenericPageInfo {
  title: string;
  url: string;
  canonicalUrl?: string;
  text: string;
  quality: GenericQuality;
}

export interface SelectionInfo {
  title: string;
  url: string;
  text: string;
}

/// Runs inside the page. Self-contained: executeScript serialises it.
export async function extractGenericPage(delayMs: number): Promise<GenericPageInfo> {
  if (delayMs > 0) {
    await new Promise((resolve) => setTimeout(resolve, delayMs));
  }

  const NOISE = [
    "script",
    "style",
    "noscript",
    "template",
    "svg",
    "canvas",
    "iframe",
    "nav",
    "footer",
    "aside",
    "form",
    "button",
    "dialog",
    "[role='navigation']",
    "[role='banner']",
    "[role='complementary']",
    "[aria-hidden='true']",
    "[hidden]",
  ].join(",");

  const BLOCK = new Set([
    "ADDRESS",
    "ARTICLE",
    "BLOCKQUOTE",
    "BR",
    "DD",
    "DIV",
    "DL",
    "DT",
    "FIELDSET",
    "FIGCAPTION",
    "FIGURE",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "HR",
    "LI",
    "MAIN",
    "OL",
    "P",
    "PRE",
    "SECTION",
    "TABLE",
    "TBODY",
    "TD",
    "TFOOT",
    "TH",
    "THEAD",
    "TR",
    "UL",
  ]);

  const meta = (name: string): string => {
    const el = document.querySelector(`meta[property="${name}"], meta[name="${name}"]`);
    return el ? String((el as HTMLMetaElement).content || "").trim() : "";
  };

  const title = meta("og:title") || String(document.title || "").trim();
  const url = location.href;
  // A page's own canonical link is the best client-side identity: tracking
  // parameters and alternate paths collapse here instead of creating a second
  // document. Only absolute http(s) values are trusted.
  let canonicalUrl = "";
  const canonicalHref = document.querySelector('link[rel~="canonical"]')?.getAttribute("href");
  if (canonicalHref) {
    try {
      const candidate = new URL(canonicalHref, location.href);
      if (candidate.protocol === "http:" || candidate.protocol === "https:") {
        canonicalUrl = candidate.href;
      }
    } catch (_) {
      // A malformed canonical link is ignored; the page URL remains the identity.
    }
  }

  const source = document.body ? document.body.cloneNode(true) : null;
  if (!source) {
    return { title, url, text: "", quality: { root: "none", chars: 0 } };
  }

  (source as Element).querySelectorAll(NOISE).forEach((el) => el.remove());

  // Prefer the page's main region, then the largest <article> (some sites mark up
  // every card as an article), then the whole body.
  const candidates = [
    (source as Element).querySelector("main"),
    (source as Element).querySelector("[role='main']"),
  ].filter((el): el is Element => Boolean(el));
  const articles = Array.from((source as Element).querySelectorAll("article"));
  if (articles.length) {
    articles.sort((a, b) => (b.textContent || "").length - (a.textContent || "").length);
    candidates.push(articles[0]);
  }
  const root: Element = candidates[0] || articles[0] || (source as Element);

  const parts: string[] = [];
  const walk = (node: Node): void => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = String(node.nodeValue || "").replace(/\s+/g, " ");
      if (text.trim()) parts.push(text);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;

    const block = BLOCK.has((node as Element).tagName);
    if (block) parts.push("\n");
    for (const child of Array.from(node.childNodes)) walk(child);
    if (block) parts.push("\n");
  };
  walk(root);

  const text = parts
    .join("")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();

  let rootKind = "body";
  if (root !== source) {
    rootKind = root.tagName === "ARTICLE" ? "article" : "main";
  }

  const linkChars = Array.from(root.querySelectorAll("a")).reduce(
    (sum, anchor) => sum + String(anchor.textContent || "").length,
    0,
  );
  const paragraphs = root.querySelectorAll("p, li, blockquote, pre").length;
  const password = Boolean(
    document.querySelector('input[type="password"], input[autocomplete="current-password"]'),
  );

  return {
    title,
    url,
    canonicalUrl,
    text,
    quality: {
      root: rootKind,
      chars: text.length,
      linkDensity: text.length ? Math.min(1, linkChars / text.length) : 0,
      paragraphs,
      password,
    },
  };
}

/// Runs inside the page. Selections are captured as notes without a URL: they
/// are content-addressed by their body, and sending the page URL as identity
/// would replace the full-page document with just the selected paragraph.
export function extractSelection(): SelectionInfo {
  const selection = String(window.getSelection() || "").trim();
  return {
    title: String(document.title || "").trim(),
    url: location.href,
    text: selection,
  };
}

export const genericAdapter: Adapter<GenericPageInfo> = {
  id: "generic",
  trusted: false,
  sourceType: "web",
  matches: () => true,
  func: extractGenericPage,
  args: (delayMs) => [delayMs || 0],
  world: null,
  format(info, knownUrl) {
    const url = info.url || knownUrl || "";
    return {
      adapter: "generic",
      trusted: false,
      title: info.title || "",
      url,
      canonicalUrl: info.canonicalUrl || url,
      sourceType: "web",
      text: info.text || "",
      quality: {
        root: info.quality?.root || "none",
        chars: Number(info.quality?.chars) || 0,
        linkDensity: Number(info.quality?.linkDensity) || 0,
        paragraphs: Number(info.quality?.paragraphs) || 0,
        password: Boolean(info.quality?.password),
      },
      warnings: [],
    };
  },
};
