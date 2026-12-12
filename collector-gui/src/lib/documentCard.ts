// Host-side mapping into the shared mem2-ui DocumentCard view-model:
// raw Doc/Hit rows become display-ready card data (snippet cleaned with
// summary fallback, source label resolved), plus the localized label set.
// buildDocumentCardLabels() is a function (not a const) so callers invoke
// it in the template and the labels re-evaluate when the locale flips.

import type { DocumentCardData, DocumentCardLabels } from "mem2-ui/DocumentCard.svelte";

import type { Category as GenCategory } from "#lib/api-types/types.gen";
import { m } from "#lib/paraglide/messages.js";
import {
  type Category,
  type CategoryKind,
  type Doc,
  type Hit,
  type SourceConfig,
} from "#lib/tauri";

import { sourcePreviewName } from "./collector/sourceKind";

export type { DocumentCardData };

/** Narrow generated categories (kind: string) to the closed
 * CategoryKind union at the card boundary; the server only assigns
 * topic/durability/language (collector categorize KINDS). */
export function toCardCategory(categories: GenCategory[] | undefined): Category[] {
  return (categories ?? []).map((c) => ({ ...c, kind: c.kind as CategoryKind }));
}

function cleanSnippet(text: string | null | undefined): string | null {
  const cleaned = text
    ?.replace(/\s+/g, " ")
    .replace(/\s*…\s*$/, "")
    .trim();
  return cleaned || null;
}

/** Localized label for a source_type machine value; unknown values pass through. */
export function sourceTypeLabel(value: string): string {
  switch (value) {
    case "note":
      return m.source_type_note();
    case "web":
      return m.source_type_web();
    case "video":
      return m.source_type_video();
    case "document":
      return m.source_type_document();
    case "other":
      return m.source_type_other();
    default:
      return value;
  }
}

/** Localized label for a category kind machine value; unknown kinds pass through. */
export function categoryKindLabel(kind: string): string {
  switch (kind) {
    case "topic":
      return m.category_kind_topic();
    case "durability":
      return m.category_kind_durability();
    case "language":
      return m.category_kind_language();
    default:
      return kind;
  }
}

function sourceLabelOf(sourceType: string): string {
  return sourceTypeLabel(sourceType);
}

/** Build a card view-model from a search/related hit. */
export function hitToCard(hit: Hit): DocumentCardData {
  return {
    id: hit.document_id,
    title: hit.title ?? null,
    snippet: cleanSnippet(hit.snippet) || cleanSnippet(hit.summary),
    sourceType: hit.source_type,
    sourceLabel: sourceLabelOf(hit.source_type),
    domain: hit.domain ?? null,
    url: hit.url ?? null,
    capturedAt: hit.captured_at,
    categories: toCardCategory(hit.categories),
    matched: hit.matched,
    distance: hit.distance,
    chunkOrdinal: hit.chunk_ordinal,
    externalId: hit.external_id ?? null,
    fallbackTitle: m.card_untitled(),
  };
}

/** Build a card view-model from a document list row. */
export function documentToCard(doc: Doc): DocumentCardData {
  return {
    id: doc.id,
    title: doc.title ?? null,
    snippet: cleanSnippet(doc.summary),
    sourceType: doc.source_type,
    sourceLabel: sourceLabelOf(doc.source_type),
    domain: doc.domain ?? null,
    url: doc.url ?? null,
    capturedAt: doc.captured_at,
    categories: toCardCategory(doc.categories),
    wordCount: doc.word_count,
    embedded: doc.embedded,
    externalId: doc.external_id ?? null,
    fallbackTitle: m.card_untitled(),
  };
}

/**
 * Whether a collected document's `external_id`
 * (`{machine}:{prefix}:{source}:{relpath}`) belongs to a source this
 * machine has configured — i.e. its file could be resolved locally
 * (same machine, or a shared/SMB root mounted here under the same
 * source name). The backend re-verifies the actual path on click.
 */
export function hasLocalCollectedSource(
  externalId: string | null | undefined,
  sources: SourceConfig[],
): boolean {
  if (!externalId) return false;
  const segments = externalId.split(":");
  if (segments.length < 4) return false;
  const sourceName = segments[2];
  return sources.some((src, i) => sourcePreviewName(src, i) === sourceName);
}

/** Localized copy for the shared card's own chrome. Call in templates so
 * the labels re-evaluate on a locale flip. */
export function buildDocumentCardLabels(): DocumentCardLabels {
  return {
    matchedBoth: m.card_matched_both(),
    matchedText: m.card_matched_text(),
    matchedSemantic: m.card_matched_semantic(),
    percentSimilar: (percent) => m.card_percent_similar({ percent }),
    vectorDistanceTitle: (distance) =>
      m.card_vector_distance_title({ distance: distance.toFixed(3) }),
    cosineDistanceTitle: (distance) =>
      m.card_cosine_distance_title({ distance: distance.toFixed(3) }),
    filterByCategory: (_kind, label) => m.card_filter_by_category({ label }),
    filterByDomain: (domain) => m.card_filter_by_domain({ domain }),
    notFullyEmbedded: m.card_not_fully_embedded(),
    openOriginal: m.card_open_original(),
    openFile: m.card_open_file(),
    chunk: (number) => m.card_chunk({ number }),
    wordCount: (count) => m.card_word_count({ count }),
  };
}
