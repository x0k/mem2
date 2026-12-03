// Adapter registry.
//
// The worker asks for "the document for this tab" and gets the same normalised
// shape whether a site-specific extractor or the generic reader produced it:
//
//   { adapter, trusted, title, url, canonicalUrl, sourceType, text,
//     quality, youtube?, warnings }
//
// Adding a site means adding one file and one entry here; nothing in
// background.js needs a site branch. The page-side functions are still serialised
// by executeScript, so each adapter keeps its extractor self-contained.

import { extractSelection, genericAdapter } from "./generic.js";
import { youtubeAdapter } from "./youtube.js";
import { runInTab } from "./run.js";

const ADAPTERS = [youtubeAdapter, genericAdapter];

export function adapterFor(rawUrl) {
  return ADAPTERS.find((adapter) => adapter.matches(rawUrl)) || genericAdapter;
}

export async function readDocument(tabId, delayMs, knownUrl) {
  let url = String(knownUrl || "");
  if (!url) {
    try {
      const tab = await chrome.tabs.get(tabId);
      url = (tab && tab.url) || "";
    } catch (_) {
      // The adapter falls back to the page's own location.
    }
  }
  const adapter = adapterFor(url);
  const info = await runInTab(
    tabId,
    adapter.func,
    adapter.args(delayMs),
    adapter.world,
  );
  return adapter.format(info, url);
}

export async function readSelection(tabId) {
  return runInTab(tabId, extractSelection, [], null);
}
