// Adapter registry.
//
// The worker asks for "the document for this tab" and gets the same normalised
// shape whether a site-specific extractor or the generic reader produced it:
//
//   { adapter, trusted, title, url, canonicalUrl, sourceType, text,
//     quality, youtube?, warnings }
//
// Adding a site means adding one file and one entry here; nothing in
// background.ts needs a site branch. The page-side functions are still serialised
// by executeScript, so each adapter keeps its extractor self-contained.

import { extractSelection, genericAdapter } from "./generic";
import type { SelectionInfo } from "./generic";
import { youtubeAdapter } from "./youtube";
import { runInTab } from "./run";
import type { Adapter } from "./types";
import type { PageDocument } from "../types";

const ADAPTERS: Adapter<any>[] = [youtubeAdapter, genericAdapter];

export function adapterFor(rawUrl: string): Adapter<any> {
  return ADAPTERS.find((adapter) => adapter.matches(rawUrl)) || genericAdapter;
}

export async function readDocument(
  tabId: number,
  delayMs: number,
  knownUrl?: string,
): Promise<PageDocument> {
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

export async function readSelection(tabId: number): Promise<SelectionInfo> {
  return runInTab(tabId, extractSelection, [], null);
}
