export interface Health {
  ok: boolean;
  version: string;
  schema_version: number;
  db_backend: string;
  embedding_model: string;
  embedding_dim: number;
  auth_mode: "static" | "oidc" | "forward-auth" | string;
  token_required: boolean;
  oidc_issuer: string | null;
  oidc_client_id: string | null;
  counts: {
    documents: number;
    chunks: number;
    pending: number;
    running: number;
    embedded: number;
    failed: number;
    dead: number;
  } | null;
}

export interface Hit {
  document_id: string;
  seq: number;
  title: string | null;
  url: string | null;
  domain: string | null;
  source_type: string;
  captured_at: string;
  score: number;
  matched: "text" | "semantic" | "both";
  snippet: string;
  summary: string | null;
  distance: number | null;
  chunk_ordinal: number | null;
}

export interface SearchResponse {
  query: string;
  mode: string;
  limit: number;
  offset: number;
  took_ms: number;
  degraded: boolean;
  total: number;
  results: Hit[];
  notes: string[];
}

/**
 * How much of a memory is still stored. The ladder only moves forward:
 * `full -> semantic -> stub`.
 */
export type StorageTier = "full" | "semantic" | "stub";

/** Source types a document may have; the order the UI lists them in. */
export const SOURCE_TYPES = ["note", "web", "video", "document", "other"] as const;

/** The filter vocabulary shared by `/search` and `/documents`. */
export interface DocumentFilters {
  domain?: string;
  source_type?: string;
  since?: string;
  until?: string;
  external_id?: string;
  url?: string;
}

export interface DocumentBody {
  id: string;
  seq: number;
  body: string | null;
  storage_tier: StorageTier;
  summary: string | null;
  title: string | null;
  url: string | null;
  external_id: string | null;
  domain: string | null;
  source_type: string;
  captured_at: string;
  updated_at: string;
  word_count: number;
  chunk_count: number;
  embedded_count: number;
  embedded: boolean;
}

export interface DocumentSummary {
  id: string;
  seq: number;
  title: string | null;
  url: string | null;
  external_id: string | null;
  domain: string | null;
  source_type: string;
  captured_at: string;
  updated_at: string;
  word_count: number;
  chunk_count: number;
  embedded_count: number;
  embedded: boolean;
  storage_tier: StorageTier;
  summary: string | null;
}

export interface ApiKey {
  id: string;
  user_id: number;
  name: string;
  prefix: string;
  created_at: string;
  last_used_at: string | null;
  revoked_at: string | null;
}

export interface NewApiKey {
  secret: string;
  key: ApiKey;
}

export interface Me {
  user: {
    id: number;
    subject: string;
    issuer: string;
    display_name: string;
  };
  auth_mode: string;
  auth: "bearer" | "session" | "forward-auth" | string;
}

export interface DiscoverResult {
  title: string | null;
  url: string;
  content: string;
  score: number | null;
}

export interface DiscoverResponse {
  query: string;
  results: DiscoverResult[];
  took_ms: number;
}
