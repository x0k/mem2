// Icons for the consolidation graph. Kept out of `icons.ts` so this module is
// only pulled in by the retention page.

import Readability from "~icons/lucide/book-open";
import Verbatim from "~icons/lucide/braces";
import Age from "~icons/lucide/clock";
import Visits from "~icons/lucide/eye";
import Domain from "~icons/lucide/globe";
import Defer from "~icons/lucide/hourglass";
import Source from "~icons/lucide/layers";
import Demote from "~icons/lucide/link";
import Entry from "~icons/lucide/play";
import Url from "~icons/lucide/route";
import Model from "~icons/lucide/sparkles";
import Stub from "~icons/lucide/unlink";

import type { PolicyNodeKind } from "./consolidation";

export const policyIcons: Record<PolicyNodeKind, typeof Entry> = {
  entry: Entry,
  domain: Domain,
  url: Url,
  source: Source,
  verbatim: Verbatim,
  readability: Readability,
  visits: Visits,
  age: Age,
  model: Model,
  demote: Demote,
  stub: Stub,
  defer: Defer,
};
