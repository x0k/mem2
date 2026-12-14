import type { DocumentCardData, DocumentCardLabels } from "mem2-ui/DocumentCard.svelte";

import { m } from "#lib/paraglide/messages.js";

import type { Category, DocumentSummary, Hit } from "./types";

/// One row in a paged memory list, whether it came from search or the archive.
export interface MemoryCard {
  /// Stable identity inside the list, so appends can skip rows already shown.
  key: string;
  document_id: string;
  title: string | null;
  url: string | null;
  domain: string | null;
  source_type: string;
  captured_at: string;
  matched?: Hit["matched"];
  snippet?: string;
  distance?: number | null;
  chunk_ordinal?: number | null;
  word_count?: number;
  embedded?: boolean;
  external_id?: string | null;
  /// Labels from the categorization job, shown as context chips.
  categories?: Category[];
}

/// One page of rows plus how the list should present it.
export interface CardPage {
  cards: MemoryCard[];
  /// Rows returned before duplicate removal, so the cursor always advances.
  count: number;
  /// Documents matching the request before paging — the full result-set
  /// size (search and list responses both report it).
  total: number;
  hasMore: boolean;
  summary?: string;
  notes?: string[];
}

export const PAGE_SIZE = 20;

export function documentCard(doc: DocumentSummary): MemoryCard {
  return {
    key: doc.id,
    document_id: doc.id,
    title: doc.title,
    url: doc.url,
    domain: doc.domain,
    source_type: doc.source_type,
    captured_at: doc.captured_at,
    snippet: doc.summary ?? undefined,
    word_count: doc.word_count,
    embedded: doc.embedded,
    external_id: doc.external_id ?? null,
    categories: doc.categories,
  };
}

export function hitCard(hit: Hit): MemoryCard {
  // Server excerpts end with an ellipsis marker (" …" for semantic previews,
  // " … " for FTS). Drop a trailing one: it can wrap onto its own line in a
  // wide card, and the snippet's line-clamp already ellipsizes overflow. A
  // leading marker stays — it signals a mid-text excerpt.
  // Collapse whitespace runs first: full chunk previews contain "\n\n"
  // paragraph breaks, which would otherwise render as a blank line inside
  // the card's line-clamped snippet.
  const snippet = hit.snippet
    .replace(/\s+/g, " ")
    .replace(/\s*…\s*$/, "")
    .trim();
  return {
    key: `${hit.document_id}:${hit.seq}`,
    document_id: hit.document_id,
    title: hit.title,
    url: hit.url,
    domain: hit.domain,
    source_type: hit.source_type,
    captured_at: hit.captured_at,
    matched: hit.matched,
    // The server returns the excerpt and the stored summary as separate fields;
    // when the text is gone the summary is the useful line to show.
    snippet: snippet || hit.summary || undefined,
    categories: hit.categories,
    distance: hit.distance,
    chunk_ordinal: hit.chunk_ordinal,
    external_id: hit.external_id ?? null,
  };
}

/// Copy for the shared DocumentCard, from this app's Paraglide catalog.
export const webDocumentCardLabels: DocumentCardLabels = {
  matchedBoth: m.card_matched_both(),
  matchedText: m.card_matched_text(),
  matchedSemantic: m.card_matched_semantic(),
  percentSimilar: (percent) => m.card_percent_similar({ percent }),
  vectorDistanceTitle: (distance) =>
    m.card_vector_distance_title({ distance: distance.toFixed(3) }),
  cosineDistanceTitle: (distance) =>
    m.card_cosine_distance_title({ distance: distance.toFixed(3) }),
  filterByCategory: (kind, label) => m.card_filter_by_category({ kind, label }),
  filterByDomain: (domain) => m.card_filter_by_domain({ domain }),
  notFullyEmbedded: m.card_not_fully_embedded(),
  openOriginal: m.common_open_original(),
  chunk: (number) => m.card_chunk({ number }),
  wordCount: (count) => m.card_word_count({ count }),
};

/// Adapt a web MemoryCard row to the shared DocumentCard view-model.
export function toDocumentCardData(item: MemoryCard): DocumentCardData {
  return {
    id: item.document_id,
    title: item.title,
    snippet: item.snippet ?? null,
    sourceType: item.source_type,
    sourceLabel: item.source_type,
    domain: item.domain,
    url: item.url,
    capturedAt: item.captured_at,
    categories: item.categories ?? [],
    matched: item.matched,
    distance: item.distance,
    chunkOrdinal: item.chunk_ordinal,
    wordCount: item.word_count,
    embedded: item.embedded,
    externalId: item.external_id ?? null,
    fallbackTitle: item.document_id,
  };
}
