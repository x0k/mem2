// Icons for the source types (`note`/`web`/`video`/`document`/`other`),
// shared by every surface that renders a source chip: the result cards and
// the document page. One map, so the glyphs cannot drift between the list
// and the detail view.
import Clapperboard from "~icons/lucide/clapperboard";
import FileText from "~icons/lucide/file-text";
import Globe from "~icons/lucide/globe";
import Layers from "~icons/lucide/layers";
import StickyNote from "~icons/lucide/sticky-note";

/** Per-source glyph shown in the leading chip of a card or document badge. */
export const sourceIcons: Record<string, typeof FileText> = {
  note: StickyNote,
  web: Globe,
  video: Clapperboard,
  document: FileText,
  other: Layers,
};

/** Glyph for a source type; unknown types fall back to the generic `FileText` icon. */
export function sourceIcon(sourceType: string): typeof FileText {
  return sourceIcons[sourceType] ?? FileText;
}
