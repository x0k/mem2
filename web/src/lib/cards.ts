import type { DocumentSummary, Hit, Tag } from "./types";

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
  tags: Tag[];
  matched?: Hit["matched"];
  snippet?: string;
  distance?: number | null;
  chunk_ordinal?: number | null;
  word_count?: number;
  embedded?: boolean;
}

/// One page of rows plus how the list should present it.
export interface CardPage {
  cards: MemoryCard[];
  /// Rows returned before duplicate removal, so the cursor always advances.
  count: number;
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
    tags: doc.tags,
    snippet: doc.summary ?? undefined,
    word_count: doc.word_count,
    embedded: doc.embedded,
  };
}

export function hitCard(hit: Hit): MemoryCard {
  return {
    key: `${hit.document_id}:${hit.seq}`,
    document_id: hit.document_id,
    title: hit.title,
    url: hit.url,
    domain: hit.domain,
    source_type: hit.source_type,
    captured_at: hit.captured_at,
    tags: hit.tags,
    matched: hit.matched,
    // The server returns the excerpt and the stored summary as separate fields;
    // when the text is gone the summary is the useful line to show.
    snippet: hit.snippet || hit.summary || undefined,
    distance: hit.distance,
    chunk_ordinal: hit.chunk_ordinal,
  };
}
