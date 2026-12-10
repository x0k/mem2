// Icons for the assigned-category kinds (`topic`/`durability`/`language`),
// shared by every surface that renders a category chip: the result cards in
// `PagedList` and the document page. One map, so the glyphs cannot drift
// between the list and the detail view.
import Hourglass from "~icons/lucide/hourglass";
import Languages from "~icons/lucide/languages";
import Tags from "~icons/lucide/tags";

import type { CategoryKind } from "./types";

/** Per-category glyph; unknown kinds fall back to the generic `Tags` icon. */
export const categoryIcons: Record<CategoryKind, typeof Tags> = {
  topic: Tags,
  durability: Hourglass,
  language: Languages,
};
