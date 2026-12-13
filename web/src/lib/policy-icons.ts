// Icons for the consolidation graph. Kept out of `icons.ts` so this module is
// only pulled in by the retention page.

import Settle from "~icons/lucide/arrow-down-to-line";
import Readability from "~icons/lucide/book-open";
import Age from "~icons/lucide/clock";
import Visits from "~icons/lucide/eye";
import Domain from "~icons/lucide/globe";
import Defer from "~icons/lucide/hourglass";
import Source from "~icons/lucide/layers";
import Entry from "~icons/lucide/play";
import Url from "~icons/lucide/route";
import Model from "~icons/lucide/sparkles";
import Category from "~icons/lucide/tags";
import Remove from "~icons/lucide/trash";

import type { PolicyNodeKind } from "./consolidation";

export const policyIcons: Record<PolicyNodeKind, typeof Entry> = {
  entry: Entry,
  domain: Domain,
  url: Url,
  source: Source,
  category: Category,
  readability: Readability,
  visits: Visits,
  age: Age,
  model: Model,
  settle: Settle,
  remove: Remove,
  defer: Defer,
};

// Accent per node kind; the shared FlowNode owns the card layout, handles
// and typography. Mid-tones (and tokens for entry/settle) read on both themes.
export const nodeAccents: Record<string, string> = {
  entry: "var(--mem2-accent)",
  domain: "#ec4899",
  url: "#3b82f6",
  source: "#f59e0b",
  readability: "#14b8a6",
  visits: "#0ea5e9",
  age: "#f97316",
  model: "#a855f7",
  settle: "var(--mem2-warn)",
  remove: "#ef4444",
  defer: "#0d9488",
};
