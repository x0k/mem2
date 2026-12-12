// Icons for the assigned-category kinds (`topic`/`durability`/`language`),
// shared by every surface that renders a category chip: the result cards
// and the document page, in both the web app and the collector GUI. One
// map, so the glyphs cannot drift between the list and the detail view
// (previously mirrored between web's category-icons.ts, a byte-identical
// copy in collector-gui, and an inline map in the gui document page).
import Hourglass from "~icons/lucide/hourglass";
import Languages from "~icons/lucide/languages";
import Tags from "~icons/lucide/tags";

import type { UiIcon } from "./types";

/** Per-category glyph by kind. */
export const categoryIcons: Record<string, UiIcon> = {
  topic: Tags,
  durability: Hourglass,
  language: Languages,
};

/** Glyph for a category kind; unknown kinds fall back to the generic `Tags` icon. */
export function categoryIcon(kind: string): UiIcon {
  return categoryIcons[kind] ?? Tags;
}
