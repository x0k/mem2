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

export interface Tag {
  kind: string;
  label: string;
}

export interface TagCount extends Tag {
  count: number;
}

export interface TagVariant {
  label: string;
  description: string;
}

export interface TagKind {
  kind: string;
  title: string;
  instructions: string;
  required: boolean;
  variants: TagVariant[];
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
  distance: number | null;
  chunk_ordinal: number | null;
  tags: Tag[];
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

export interface DocumentBody {
  id: string;
  seq: number;
  body: string;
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
  tags: Tag[];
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
  tags: Tag[];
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
