// Adapter registry types.
//
// The worker asks for "the document for this tab" and gets the same normalised
// shape whether a site-specific extractor or the generic reader produced it.
// Every page-side `func` must stay self-contained: `chrome.scripting` serialises
// it and cannot carry imports.

import type { PageDocument } from "../types";

export interface Adapter<Info> {
  id: string;
  trusted: boolean;
  sourceType: string;
  matches(url: string): boolean;
  func: (...args: any[]) => Info | Promise<Info>;
  args(delayMs: number): unknown[];
  world: "MAIN" | "ISOLATED" | null;
  format(info: Info, knownUrl: string): PageDocument;
}
