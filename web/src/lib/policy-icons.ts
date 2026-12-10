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
