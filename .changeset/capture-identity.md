---
default: major
---

# Client-chosen identity and verbatim captures

`POST /documents` is now a client-agnostic document store. The old `POST /capture` write route is removed (`/capture` is still the web UI's manual-capture page, but it accepts no API writes). A capture may carry an `external_id`: a stable, case-sensitive client key. The same key with a new body updates that document in place (new `seq`, derived rows replaced); the same key with the same body is a duplicate. Captures without a key keep the old content-hash identity, and the two namespaces never merge.

`url` is provenance only and is stored exactly as sent. The server no longer canonicalises it, dedupes by it, or derives an upsert target from it, so clients that want page identity send the captured URL, canonicalised, as `external_id`. Any scheme is accepted; `domain` is derived only for http(s).

A new `processing` field selects `prose` (default: normalise, chunk, index and embed) or `verbatim` (store the bytes exactly, no FTS row, no chunks, no embeddings, no tagging). Verbatim requires a non-empty `external_id`, because it has no content-hash fallback.

`matched_by` is now `none | external_id | content_hash | idempotency_key`; the old `canonical_url` value is gone. `GET /search` and `GET /documents` accept `external_id` and `url` filters.

URL canonicalisation lives in a new `urlcanon` crate, shared by the server and the browser extension (compiled to WebAssembly for the extension). Client keys and the server's `domain` extraction therefore come from the same code instead of drifting apart.

Schema v4 adds `document.external_id` with a unique partial index per user. Existing web captures are backfilled with their URL as the key, newest row per URL only. This is a breaking change for clients that relied on URL-based upserts, so upgrade the extension and any custom clients together.
