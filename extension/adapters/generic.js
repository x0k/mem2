// Generic readable-page adapter.
//
// This is the fallback for every site without a specific adapter. It removes
// boilerplate, prefers `<main>` or the largest `<article>`, and reports enough
// quality numbers for the worker to reject app shells and feeds.

/// Runs inside the page. Self-contained: executeScript serialises it.
export async function extractGenericPage(delayMs) {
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

  const meta = (name) => {
    const el = document.querySelector(
      `meta[property="${name}"], meta[name="${name}"]`,
    );
    return el ? String(el.content || "").trim() : "";
  };

  const title = meta("og:title") || String(document.title || "").trim();
  const url = location.href;

  const source = document.body ? document.body.cloneNode(true) : null;
  if (!source) {
    return { title, url, text: "", quality: { root: "none", chars: 0 } };
  }

  source.querySelectorAll(NOISE).forEach((el) => el.remove());

  // Prefer the page's main region, then the largest <article> (some sites mark up
  // every card as an article), then the whole body.
  const candidates = [
    source.querySelector("main"),
    source.querySelector("[role='main']"),
  ].filter(Boolean);
  const articles = Array.from(source.querySelectorAll("article"));
  if (articles.length) {
    articles.sort(
      (a, b) => (b.textContent || "").length - (a.textContent || "").length,
    );
    candidates.push(articles[0]);
  }
  const root = candidates[0] || articles[0] || source;

  const parts = [];
  const walk = (node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = String(node.nodeValue || "").replace(/\s+/g, " ");
      if (text.trim()) parts.push(text);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;

    const block = BLOCK.has(node.tagName);
    if (block) parts.push("\n");
    for (const child of node.childNodes) walk(child);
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
    document.querySelector(
      'input[type="password"], input[autocomplete="current-password"]',
    ),
  );

  return {
    title,
    url,
    text,
    quality: {
      root: rootKind,
      chars: text.length,
      linkDensity: text.length
        ? Math.min(1, linkChars / text.length)
        : 0,
      paragraphs,
      password,
    },
  };
}

/// Runs inside the page. Selections are captured as notes without a URL: sending
/// the page URL would hit the server's canonical-URL refresh and replace the full
/// page document with just the selected paragraph.
export function extractSelection() {
  const selection = String(window.getSelection() || "").trim();
  return {
    title: String(document.title || "").trim(),
    url: location.href,
    text: selection,
  };
}

export const genericAdapter = {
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
      canonicalUrl: url,
      sourceType: "web",
      text: info.text || "",
      quality: info.quality || { root: "none", chars: 0 },
      warnings: [],
    };
  },
};
