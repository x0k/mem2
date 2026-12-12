// Host-side mapping into the shared mem2-ui DocumentCard view-model:
// raw Doc/Hit rows become display-ready card data (snippet cleaned with
// summary fallback, source label resolved), plus the English label set
// (this app has no i18n catalog yet; a future RU catalog supplies these).

import type { DocumentCardData, DocumentCardLabels } from "mem2-ui/DocumentCard.svelte";

import type { Category as GenCategory } from "#lib/api-types/types.gen";
import {
  SOURCE_TYPES,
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

function sourceLabelOf(sourceType: string): string {
  return SOURCE_TYPES.find((t) => t.value === sourceType)?.label ?? sourceType;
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
    fallbackTitle: "Untitled",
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
    fallbackTitle: "Untitled",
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

/** English copy for the shared card's own chrome. */
export const documentCardLabels: DocumentCardLabels = {
  matchedBoth: "both",
  matchedText: "text",
  matchedSemantic: "semantic",
  percentSimilar: (percent) => `${percent}% similar`,
  vectorDistanceTitle: (distance) => `Cosine distance ${distance.toFixed(3)}`,
  cosineDistanceTitle: (distance) => `Cosine distance ${distance.toFixed(3)}`,
  filterByCategory: (_kind, label) => `Filter by category ${label}`,
  filterByDomain: (domain) => `Filter by domain ${domain}`,
  notFullyEmbedded: "not fully embedded",
  openOriginal: "Open original",
  openFile: "Open file",
  chunk: (number) => `chunk ${number}`,
  wordCount: (count) => `${count} word${count === 1 ? "" : "s"}`,
};
