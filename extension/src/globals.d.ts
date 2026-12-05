// Globals the page-side code reads but the DOM lib does not declare.

interface Mem2Highlighter {
  pulse(): void;
  teardown(): void;
}

interface Window {
  __mem2Highlighter?: Mem2Highlighter;
  ytInitialPlayerResponse?: unknown;
  ytInitialData?: unknown;
  ytcfg?: unknown;
}

interface HTMLElement {
  getPlayerResponse?: () => any;
}
