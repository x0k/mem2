// A lightweight page highlighter, in the spirit of the Obsidian Web Clipper.
//
// The popup injects this page-side function. It adds a small floating toolbar;
// selecting text wraps it in a <mark>. "Save to mem2" sends all highlighted
// passages as one note, with the page URL as a source line. Nothing is stored
// until the user presses Save, and the marks are removed afterwards.
//
// The function is serialised by chrome.scripting.executeScript, so it must be
// self-contained: no imports, no module constants. Localized toolbar text
// therefore arrives as an argument (resolved by the worker from the shared
// ui dictionary for the stored locale) — everything the function needs is
// either in that argument or defined in its own body. That includes the
// toolbar's Save call below: it uses the callback-style `chrome.runtime`
// global both browsers expose to isolated-world injected funcs, rather than
// the promise-style `browser` namespace the extension contexts use.

export interface HighlighterStrings {
  locale: string;
  save: string;
  clear: string;
  cancel: string;
  saving: string;
  selectFirst: string;
  saveFailed: string;
  savedToOutbox: string;
  /** "{count}" templates keyed by plural category (en/ru CLDR forms). */
  highlightCount: Record<string, string>;
  highlightSaved: Record<string, string>;
}

interface HighlighterResponse {
  ok?: boolean;
  error?: string;
  queued?: boolean;
  count?: number;
}

export function startHighlighter(strings: HighlighterStrings): {
  active: boolean;
  existing?: boolean;
} {
  // Plural category for the two shipped locales (CLDR cardinals). Kept
  // inside the serialized body like everything else the page needs.
  const forms = (templates: Record<string, string>, count: number): string => {
    const n = Math.abs(count);
    let category: string;
    if (strings.locale === "ru") {
      const mod10 = n % 10;
      const mod100 = n % 100;
      if (mod10 === 1 && mod100 !== 11) category = "one";
      else if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) category = "few";
      else if (mod10 === 0 || (mod10 >= 5 && mod10 <= 9) || (mod100 >= 11 && mod100 <= 14))
        category = "many";
      else category = "other";
    } else {
      category = n === 1 ? "one" : "other";
    }
    return (templates[category] ?? templates.other ?? "").replace("{count}", String(count));
  };
  const existing = window.__mem2Highlighter;
  if (existing) {
    existing.pulse();
    return { active: true, existing: true };
  }

  const MARK = "mark[data-mem2-highlight]";
  const host = document.createElement("div");
  host.setAttribute("data-mem2-highlighter", "1");
  host.style.cssText = [
    "position:fixed",
    "right:16px",
    "bottom:16px",
    "z-index:2147483647",
    "display:block",
    "max-width:calc(100vw - 32px)",
    "font:13px/1.3 system-ui,-apple-system,'Segoe UI',sans-serif",
  ].join(";");
  const root = host.attachShadow({ mode: "open" });

  const css = `
    .bar {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 8px;
      max-width: calc(100vw - 32px);
      padding: 8px 10px;
      border: 1px solid #2c333d;
      border-radius: 10px;
      background: #14161a;
      color: #e8eaed;
      box-shadow: 0 6px 24px rgba(0, 0, 0, 0.45);
    }
    .count { color: #9aa4b2; white-space: nowrap; }
    button {
      border: 1px solid #2c333d;
      border-radius: 7px;
      padding: 6px 9px;
      background: transparent;
      color: #e8eaed;
      font: inherit;
      cursor: pointer;
    }
    button[data-act="save"] {
      border-color: #7aa2f7;
      background: #7aa2f7;
      color: #10131a;
      font-weight: 600;
    }
    button:disabled { opacity: 0.45; cursor: default; }
    .status { color: #9ee6a8; font-size: 12px; max-width: 220px; }
    .status.err { color: #ff9a9a; }
    /* The toolbar floats on arbitrary pages, so it follows the page's (the
       OS's) scheme rather than the extension pages' stored preference —
       which a serialised page-side function cannot read synchronously. */
    @media (prefers-color-scheme: light) {
      .bar {
        border-color: #d6d6df;
        background: #ffffff;
        color: #17171d;
        box-shadow: 0 6px 24px rgba(0, 0, 0, 0.18);
      }
      .count { color: #5d5d6e; }
      button { border-color: #d6d6df; color: #17171d; }
      button[data-act="save"] { border-color: #1c63d8; background: #1c63d8; color: #ffffff; }
      .status { color: #14713c; }
      .status.err { color: #bb1d1d; }
    }
  `;
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    root.adoptedStyleSheets = [sheet];
  } catch (_) {
    const style = document.createElement("style");
    style.textContent = css;
    root.appendChild(style);
  }

  const bar = document.createElement("div");
  bar.className = "bar";
  const count = document.createElement("span");
  count.className = "count";
  const save = document.createElement("button");
  save.dataset.act = "save";
  save.textContent = strings.save;
  const clear = document.createElement("button");
  clear.dataset.act = "clear";
  clear.textContent = strings.clear;
  const cancel = document.createElement("button");
  cancel.dataset.act = "cancel";
  cancel.textContent = strings.cancel;
  const status = document.createElement("span");
  status.className = "status";
  bar.append(count, save, clear, cancel, status);
  root.appendChild(bar);
  document.documentElement.appendChild(host);

  const marks = (): HTMLElement[] =>
    Array.from(document.querySelectorAll<HTMLElement>(MARK)).filter((mark) => !host.contains(mark));

  const update = (): void => {
    const total = marks().length;
    count.textContent = forms(strings.highlightCount, total);
    save.disabled = total === 0;
  };

  const setStatus = (text: string, error?: boolean): void => {
    status.textContent = text || "";
    status.className = error ? "status err" : "status";
  };

  const unwrap = (mark: Element): void => {
    const parent = mark.parentNode;
    if (!parent) return;
    while (mark.firstChild) parent.insertBefore(mark.firstChild, mark);
    mark.remove();
  };

  const clearMarks = (): void => {
    for (const mark of marks()) unwrap(mark);
    update();
  };

  const inMark = (node: Node | null): boolean => {
    if (!node) return false;
    const element = node.nodeType === Node.ELEMENT_NODE ? (node as Element) : node.parentElement;
    return Boolean(element && element.closest(MARK));
  };

  const wrapSelection = (range: Range): boolean => {
    if (inMark(range.startContainer) || inMark(range.endContainer)) {
      return false;
    }
    const fragment = range.cloneContents();
    if (fragment.querySelector && fragment.querySelector(MARK)) return false;

    const mark = document.createElement("mark");
    mark.setAttribute("data-mem2-highlight", "1");
    mark.style.setProperty("background-color", "#ffe58a", "important");
    mark.style.setProperty("color", "inherit", "important");
    mark.style.setProperty("border-radius", "2px", "important");

    try {
      range.surroundContents(mark);
    } catch (_) {
      // A selection that crosses block boundaries cannot be surrounded. Move
      // its contents into the mark instead; the browser still renders it.
      try {
        const contents = range.extractContents();
        mark.appendChild(contents);
        range.insertNode(mark);
      } catch (_) {
        return false;
      }
    }
    return true;
  };

  const onMouseUp = (event: MouseEvent): void => {
    if (host.contains(event.target as Node)) return;
    const selection = document.getSelection();
    if (!selection || selection.isCollapsed || !selection.rangeCount) return;
    const range = selection.getRangeAt(0);
    if (!range || range.collapsed) return;
    if (wrapSelection(range)) {
      setStatus("");
      update();
    }
    selection.removeAllRanges();
  };

  const teardown = (): void => {
    document.removeEventListener("mouseup", onMouseUp, true);
    clearMarks();
    host.remove();
    delete window.__mem2Highlighter;
  };

  const doSave = (): void => {
    const texts = marks()
      .map((mark) =>
        String(mark.innerText || mark.textContent || "")
          .replace(/\s+/g, " ")
          .trim(),
      )
      .filter(Boolean);
    if (!texts.length) {
      setStatus(strings.selectFirst, true);
      return;
    }

    save.disabled = true;
    save.textContent = strings.saving;
    setStatus("");
    chrome.runtime.sendMessage(
      {
        type: "save-highlights",
        title: String(document.title || "").trim(),
        url: location.href,
        highlights: texts,
      },
      (response: HighlighterResponse | undefined) => {
        const error = chrome.runtime.lastError;
        if (error || !response || !response.ok) {
          save.disabled = false;
          save.textContent = strings.save;
          setStatus(
            (response && response.error) || (error && error.message) || strings.saveFailed,
            true,
          );
          return;
        }
        setStatus(
          response.queued
            ? strings.savedToOutbox
            : forms(strings.highlightSaved, Number(response.count) || 0),
          false,
        );
        clearMarks();
        setTimeout(teardown, 900);
      },
    );
  };

  save.addEventListener("click", doSave);
  clear.addEventListener("click", clearMarks);
  cancel.addEventListener("click", teardown);
  document.addEventListener("mouseup", onMouseUp, true);
  update();

  window.__mem2Highlighter = {
    pulse() {
      host.style.outline = "2px solid #7aa2f7";
      host.style.borderRadius = "10px";
      setTimeout(() => {
        host.style.outline = "";
      }, 900);
    },
    teardown,
  };

  return { active: true };
}
