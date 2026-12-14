import {
  bulkDocuments as bulkDocumentsOp,
  createDocumentInternal as createDocumentInternalOp,
  createKey as createKeyOp,
  deleteAllDocuments as deleteAllDocumentsOp,
  deleteDocument as deleteDocumentOp,
  discoverRoute as discoverRouteOp,
  getConsolidation as getConsolidationOp,
  getDocument as getDocumentOp,
  getRelatedDocuments as getRelatedDocumentsOp,
  health as healthOp,
  listCategories as listCategoriesOp,
  listDocuments as listDocumentsOp,
  listKeys as listKeysOp,
  me as meOp,
  putConsolidation as putConsolidationOp,
  resetConsolidation as resetConsolidationOp,
  resetDeferredReviews as resetDeferredReviewsOp,
  revokeKey as revokeKeyOp,
  searchPost as searchPostOp,
} from "./api-client/sdk.gen";
import type {
  BulkQuery,
  BulkResponse,
  CaptureResult,
  CreateDocumentInternalData,
  DiscoverRouteData,
  ListDocumentsData,
  SearchPostData,
} from "./api-client/types.gen";
import type { Policy } from "./consolidation";
import type {
  ApiKey,
  CategoriesResponse,
  DeletedResponse,
  DiscoverResponse,
  DocumentBody,
  Health,
  ListDocumentsResponse,
  Me,
  NewApiKey,
  RelatedResponse,
  ResetReviewsResponse,
  SearchResponse,
} from "./types";

/**
 * Typed wrappers over the generated Hey API SDK (`./api-client`). The
 * generated client is configured in `./hey-api.ts` to run through
 * `mem2Fetch` (CSRF + rotated-token retry) and to throw, so these wrappers
 * only unwrap `data` and give call sites the ergonomic shapes they already
 * had (`api<T>(path, init)` before). Response types come from `./types`,
 * which aliases the generated schema types. Session bootstrap stays on the
 * raw transport in `./api` — it is what makes a CSRF token available.
 */

export async function getHealth(signal?: AbortSignal): Promise<Health> {
  const { data } = await healthOp({ signal, throwOnError: true });
  return data;
}

let healthPromise: Promise<Health> | null = null;

export function loadHealth(force = false): Promise<Health> {
  if (force || !healthPromise) {
    healthPromise = getHealth().catch((error) => {
      healthPromise = null;
      throw error;
    });
  }
  return healthPromise;
}

export async function getMe(signal?: AbortSignal): Promise<Me> {
  const { data } = await meOp({ signal, throwOnError: true });
  return data;
}

// The casts below are the one place the generated schema types (loose
// `Option` fields, `kind: string`) are narrowed to `./types` (always-present
// fields, closed `CategoryKind` set). Both narrowings are server invariants
// the schema cannot express.
export async function searchPost(
  body: SearchPostData["body"],
  signal?: AbortSignal,
): Promise<SearchResponse> {
  const { data } = await searchPostOp({ body, query: {}, signal, throwOnError: true });
  return data as SearchResponse;
}

export async function listDocuments(
  query: ListDocumentsData["query"],
  signal?: AbortSignal,
): Promise<ListDocumentsResponse> {
  const { data } = await listDocumentsOp({ query, signal, throwOnError: true });
  return data as ListDocumentsResponse;
}

export async function listCategories(signal?: AbortSignal): Promise<CategoriesResponse> {
  const { data } = await listCategoriesOp({ signal, throwOnError: true });
  return data;
}

/**
 * Capture through the internal create route: the server derives
 * `external_id` from the canonical URL when the body carries none, so
 * callers never canonicalise (and a pasted URL updates its own memory).
 */
export async function createDocument(
  body: CreateDocumentInternalData["body"],
  options: { signal?: AbortSignal; idempotencyKey?: string } = {},
): Promise<CaptureResult> {
  const { data } = await createDocumentInternalOp({
    body,
    signal: options.signal,
    throwOnError: true,
    ...(options.idempotencyKey ? { headers: { "Idempotency-Key": options.idempotencyKey } } : {}),
  });
  return data;
}

export async function getDocument(id: string, signal?: AbortSignal): Promise<DocumentBody> {
  const { data } = await getDocumentOp({ path: { id }, signal, throwOnError: true });
  return data as DocumentBody;
}

export async function getRelatedDocuments(
  id: string,
  limit?: number,
  signal?: AbortSignal,
): Promise<RelatedResponse> {
  const { data } = await getRelatedDocumentsOp({
    path: { id },
    query: { limit },
    signal,
    throwOnError: true,
  });
  return data as RelatedResponse;
}

export async function deleteDocument(id: string, signal?: AbortSignal): Promise<void> {
  await deleteDocumentOp({ path: { id }, signal, throwOnError: true });
}

export async function bulkDeleteDocuments(
  ids: string[],
  signal?: AbortSignal,
): Promise<BulkResponse> {
  const { data } = await bulkDocumentsOp({
    body: { operation: "delete", ids },
    signal,
    throwOnError: true,
  });
  return data;
}

/**
 * Deletes every document the given search query — or, with no `q`, the given
 * filters — selects, minus `excludeIds` (individually deselected cards), via
 * the `query` selection of the bulk endpoint's `delete` operation. This is
 * the server side of "select all matching": the server resolves the query, so results never
 * paged into the client are included. (How many that is needs no counting
 * call — search and list responses already carry the matching `total`.)
 */
export async function bulkDeleteDocumentsByQuery(
  query: BulkQuery,
  options: { excludeIds?: string[]; signal?: AbortSignal } = {},
): Promise<BulkResponse> {
  const { data } = await bulkDocumentsOp({
    body: {
      operation: "delete",
      query,
      exclude_ids: options.excludeIds,
    },
    signal: options.signal,
    throwOnError: true,
  });
  return data;
}

export async function deleteAllDocuments(signal?: AbortSignal): Promise<DeletedResponse> {
  const { data } = await deleteAllDocumentsOp({ signal, throwOnError: true });
  return data;
}

export async function discover(
  body: DiscoverRouteData["body"],
  signal?: AbortSignal,
): Promise<DiscoverResponse> {
  const { data } = await discoverRouteOp({ body, signal, throwOnError: true });
  return data as DiscoverResponse;
}

export interface ConsolidationResponse {
  pipeline: Policy;
}

export async function getConsolidation(signal?: AbortSignal): Promise<ConsolidationResponse> {
  const { data } = await getConsolidationOp({ signal, throwOnError: true });
  // The server only ever stores version 1, which the generated schema types
  // as `number`; the editor's `Policy` pins the literal.
  return data as unknown as ConsolidationResponse;
}

export async function putConsolidation(
  pipeline: Policy,
  signal?: AbortSignal,
): Promise<ConsolidationResponse> {
  const { data } = await putConsolidationOp({ body: { pipeline }, signal, throwOnError: true });
  return data as unknown as ConsolidationResponse;
}

export async function resetConsolidation(signal?: AbortSignal): Promise<ConsolidationResponse> {
  const { data } = await resetConsolidationOp({ signal, throwOnError: true });
  return data as unknown as ConsolidationResponse;
}

export async function resetDeferredReviews(signal?: AbortSignal): Promise<ResetReviewsResponse> {
  const { data } = await resetDeferredReviewsOp({ signal, throwOnError: true });
  return data;
}

export async function listKeys(signal?: AbortSignal): Promise<{ keys: ApiKey[] }> {
  const { data } = await listKeysOp({ signal, throwOnError: true });
  return data as { keys: ApiKey[] };
}

export async function createKey(name: string, signal?: AbortSignal): Promise<NewApiKey> {
  const { data } = await createKeyOp({ body: { name }, signal, throwOnError: true });
  return data;
}

export async function revokeKey(id: string, signal?: AbortSignal): Promise<void> {
  await revokeKeyOp({ path: { id }, signal, throwOnError: true });
}
