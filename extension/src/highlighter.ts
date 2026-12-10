// A lightweight page highlighter, in the spirit of the Obsidian Web Clipper.
//
// The popup injects this page-side function. It adds a small floating toolbar;
// selecting text wraps it in a <mark>. "Save to mem2" sends all highlighted
// passages as one note, with the page URL as a source line. Nothing is stored
// until the user presses Save, and the marks are removed afterwards.
//
// The function is serialised by chrome.scripting.executeScript, so it must be
// self-contained: no imports, no module constants.

interface HighlighterResponse {
  ok?: boolean;
  error?: string;
  queued?: boolean;
  count?: number;
}

export function startHighlighter(): { active: boolean; existing?: boolean } {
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
  save.textContent = "Save to mem2";
  const clear = document.createElement("button");
  clear.dataset.act = "clear";
  clear.textContent = "Clear";
  const cancel = document.createElement("button");
  cancel.dataset.act = "cancel";
  cancel.textContent = "Cancel";
  const status = document.createElement("span");
  status.className = "status";
  bar.append(count, save, clear, cancel, status);
  root.appendChild(bar);
  document.documentElement.appendChild(host);

  const marks = (): HTMLElement[] =>
    Array.from(document.querySelectorAll<HTMLElement>(MARK)).filter((mark) => !host.contains(mark));

  const update = (): void => {
    const total = marks().length;
    count.textContent = `${total} highlight${total === 1 ? "" : "s"}`;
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
      setStatus("Select some text first.", true);
      return;
    }

    save.disabled = true;
    save.textContent = "Saving…";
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
          save.textContent = "Save to mem2";
          setStatus(
            (response && response.error) || (error && error.message) || "Save failed.",
            true,
          );
          return;
        }
        setStatus(
          response.queued
            ? "Saved to the outbox."
            : `Saved ${response.count} highlight${response.count === 1 ? "" : "s"}.`,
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
