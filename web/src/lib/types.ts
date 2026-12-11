import type {
  ApiKey as ApiKeySchema,
  CaptureInput as CaptureInputSchema,
  Category as CategorySchema,
  CategoryCount as CategoryCountSchema,
  DiscoverResponse as DiscoverResponseSchema,
  DiscoverResult as DiscoverResultSchema,
  Doc as DocSchema,
  DocBody as DocBodySchema,
  HealthResponse,
  Hit as HitSchema,
  ListDocumentsResponse as ListDocumentsResponseSchema,
  CategoriesResponse,
  DeletedResponse,
  MeResponse,
  NewApiKey as NewApiKeySchema,
  RelatedResponse as RelatedResponseSchema,
  ResetReviewsResponse,
  SearchResponse as SearchResponseSchema,
  StorageTier as StorageTierSchema,
} from "./api-client/types.gen";

/**
 * The wire types, generated from `server/openapi.json` by Hey API
 * (regenerate with `pnpm --filter mem2-web run generate:api` after the
 * server spec changes). These aliases keep the names the UI already imports;
 * the shapes themselves are the server's, so a renamed or retyped field
 * fails compilation here instead of drifting silently.
 */
export type Health = HealthResponse;

/** The fixed categorization kinds the server writes (`server/src/categorize.rs`).
 * The schema carries `kind` as a plain string, so the closed set is named here. */
export type CategoryKind = "topic" | "durability" | "language";

/**
 * One label from the categorization job: a fixed question (`topic`,
 * `durability`, `language`) and the choice made for it. At most one per kind.
 */
export type Category = Omit<CategorySchema, "kind"> & { kind: CategoryKind };

/** One used label and how many of the owner's documents carry it (`GET /categories`). */
export type CategoryCount = CategoryCountSchema;

// The server serialises every field of these response DTOs (an `Option` is
// present as `null`, never omitted), but the schema marks `Option` fields
// omittable. `Required<>` restores the always-present reading the UI relies
// on, and `categories` is narrowed to the closed `CategoryKind` set above.
export type Hit = Omit<Required<HitSchema>, "categories"> & { categories: Category[] };

export type SearchResponse = Omit<SearchResponseSchema, "results"> & { results: Hit[] };

/** Documents closest to one memory by embedding similarity (`GET /documents/{id}/related`). */
export type RelatedResponse = Omit<RelatedResponseSchema, "related"> & { related: Hit[] };

/**
 * How much of a memory is still stored. The ladder only moves forward:
 * `full -> semantic -> stub`.
 */
export type StorageTier = StorageTierSchema;

/** Source types a document may have; the order the UI lists them in. */
export const SOURCE_TYPES = ["note", "web", "video", "document", "other"] as const;

/** The filter vocabulary shared by `/search` and `/documents`. Not a wire
 * schema of its own: it is flattened into the query string and the
 * `POST /search` body, so it stays hand-written. */
export interface DocumentFilters {
  domain?: string;
  source_type?: string;
  since?: string;
  until?: string;
  external_id?: string;
  url?: string;
  /** Required `kind:label` categories (repeatable); OR within a kind, AND across kinds. */
  category?: string[];
}

export type DocumentBody = Omit<Required<DocBodySchema>, "categories"> & {
  categories: Category[];
};

export type DocumentSummary = Omit<Required<DocSchema>, "categories"> & {
  categories: Category[];
};

export type ListDocumentsResponse = Omit<ListDocumentsResponseSchema, "documents"> & {
  documents: DocumentSummary[];
};

export type { CategoriesResponse, DeletedResponse, ResetReviewsResponse };

/** The `POST /documents` body, as generated. */
export type CaptureInput = CaptureInputSchema;

export type ApiKey = Required<ApiKeySchema>;

export type NewApiKey = NewApiKeySchema;

export type Me = MeResponse;

export type DiscoverResult = Required<DiscoverResultSchema>;

export type DiscoverResponse = Omit<DiscoverResponseSchema, "results"> & {
  results: DiscoverResult[];
};
