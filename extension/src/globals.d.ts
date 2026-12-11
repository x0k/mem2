// Globals the page-side code reads but the DOM lib does not declare.

// The unified promise-style WebExtension namespace. Firefox always provided
// `browser`; Chrome ships the identical namespace from version 148, which
// the Chromium manifest now requires (`minimum_chrome_version`), so code
// uses `browser.*` unconditionally with the manifest-enforced floor - no
// polyfill, no runtime guard. @types/chrome declares the namespace's types;
// this just names the global after the namespace both browsers share.
declare const browser: typeof chrome;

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
