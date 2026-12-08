// Search-term highlighting through the CSS Custom Highlight API.
//
// Ranges are registered against one named highlight, so every marked word in
// the page shares a single `::highlight()` style and the text nodes themselves
// are never modified. Browsers without the API simply show unmarked text.

const NAME = "mem2-search";

/// Elements currently asking to be marked, with the query last applied to them.
const sources = new Map<HTMLElement, string>();

let queued = false;

function supported(): boolean {
  return typeof CSS !== "undefined" && "highlights" in CSS && typeof Highlight !== "undefined";
}

function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/// Query words with edge punctuation removed, longest first so a longer term
/// wins over a prefix of it.
function pattern(query: string): RegExp | null {
  const words = query
    .trim()
    .split(/\s+/)
    .map((term) => term.replace(/^["'“‘.,;:!?*()]+|["'”’.,;:!?*()]+$/g, ""))
    .filter(Boolean);
  const unique = [...new Set(words)].sort((a, b) => b.length - a.length);
  if (unique.length === 0) return null;
  return new RegExp(unique.map(escapeRegExp).join("|"), "gi");
}

function* rangesIn(root: Node, pattern: RegExp): Generator<Range> {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.textContent ?? "";
    for (const match of text.matchAll(pattern)) {
      const start = match.index ?? 0;
      const range = new Range();
      range.setStart(node, start);
      range.setEnd(node, start + match[0].length);
      yield range;
    }
  }
}

function apply(): void {
  if (!supported()) return;
  const ranges: Range[] = [];
  for (const [node, query] of sources) {
    if (!node.isConnected) {
      sources.delete(node);
      continue;
    }
    const match = pattern(query);
    if (match) ranges.push(...rangesIn(node, match));
  }
  if (ranges.length === 0) CSS.highlights.delete(NAME);
  else CSS.highlights.set(NAME, new Highlight(...ranges));
}

/// Batches the many registrations that a card list makes in one update.
function schedule(): void {
  if (queued) return;
  queued = true;
  queueMicrotask(() => {
    queued = false;
    apply();
  });
}

/// Marks `query` inside `node` until the returned cleanup runs.
export function registerHighlight(node: HTMLElement, query: string): () => void {
  sources.set(node, query);
  schedule();
  return () => {
    sources.delete(node);
    schedule();
  };
}

/// The first range a query matches in `root`, for scrolling the detail page.
export function firstMatchRange(root: Node, query: string): Range | null {
  const match = pattern(query);
  if (!match) return null;
  for (const range of rangesIn(root, match)) return range;
  return null;
}
