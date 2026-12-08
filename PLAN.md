# Storage tiers and retention

Status: implemented (schema v7).

## Goal

Let a user trade disk space for detail as memories age. A document moves through
a monotone ladder; each step only removes data, and the first step is where
almost all of the saving is.

| tier | body | FTS | chunk geometry | vectors | ~KiB/doc | saving |
|---|---|---|---|---:|---:|---:|
| `full` | plain | yes | yes | yes | 24.2 | — |
| `archived` | gzip | no | yes | yes | ~6.0 | ~75% |
| `semantic` | gone | no | yes | yes | ~4.8 | ~80% |
| `stub` | gone | no | no | no | ~3.2 | ~87% |

Sizes are from the 20k-document benchmark (`docs/src/content/docs/benchmark.md`).

- `archived` ("semantic + cold") is still found by the semantic leg and its text
  can be restored. `full <-> archived` is free (local CPU, no API).
- `semantic` keeps semantic recall, loses the original text.
- `stub` keeps only the document row, tags and hashes.
- `archived -> semantic`, `archived -> stub`, `semantic -> stub` and every move
  out of `stub` are irreversible.

## Why this shape

- Vectors are independent of `chunk` rows: `vec::search` returns
  `document_seq`, and the search merge joins on it. Dropping text does not break
  the semantic leg. Snippet and `chunk_ordinal` are the only losses.
- Keep the chunk geometry (`ordinal`, `start`, `length`) until `stub`, with an
  empty `text`. It keeps `vec.chunk_id` valid and makes `archived -> full` a
  local operation: decompress, refill chunk text with
  `substr(body, start+1, length)`, reinsert the FTS row. No re-embedding,
  because chunk boundaries were preserved exactly.
- `chunk.text` duplicates `body` (`start`/`length` are character offsets), so
  the `full` tier could also stop storing it. This is a separate, corpus-wide
  ~17% saving and is **not** part of this change.
- The biggest structure is the FTS trigram index. Dropping it at `archived` is
  the whole point; compressing the body alone saves little because the index
  dominates.

## Invariants

1. A document may only enter `archived`/`semantic` when every chunk has a
   vector. Otherwise it becomes invisible: no text leg and incomplete semantic
   coverage. `store::set_tier` / `PostgresStore::set_tier` check the vector count
   before dropping the FTS row and answer `TierError::NotEmbedded`; the document
   stays `full`. `stub` is exempt because it is the explicit "forget" move.
2. The embedding worker and the tag worker only claim chunks/documents of `full`
   documents. `requeue` also only touches `full` rows. Archived and semantic
   documents keep vectors, so they do not need re-embedding; a model change is
   still a fresh database (model pinning in `sqlite::open`).
3. A re-capture by `external_id` resets the document to `full` and clears
   `body_z`, because it allocates a new `seq` and replaces the derived rows.
4. `verbatim` documents have no chunks, FTS row or vectors. They may go to
   `archived` (compressed text) or `stub`, never to `semantic`
   (`TierError::NoChunks`).
5. `GET /documents/{id}` decompresses an archived body transparently. It
   returns `"body": null` for `semantic`/`stub` and always reports
   `storage_tier`.
6. Search still produces an excerpt for an archived document: `chunks_by_id`
   joins `document`, decompresses `body_z` once per document and slices
   `start..start+length` characters. `semantic`/`stub` hits fall back to the
   title.

## As implemented

- `server/src/tier.rs`: `StorageTier` (ordered enum), `can_move`, gzip
  `compress`/`decompress`, `visible_body`, `slice_chars`, `TierError`.
- Schema v5: `document.storage_tier` (default `full`), `document.body_z`,
  index `(user_id, storage_tier, captured_at)`. Schema v6: `retention_rule`.
  Schema v7: `user.retention_seeded`.
- `Store::set_tier` on both backends. One transaction per move; SQLite deletes /
  reinserts the FTS row, blanks / refills chunk text, and deletes chunk rows for
  `stub`. Postgres relies on `body ILIKE` text search (empty body stops
  matching) and `chunk_vec` cascades from `chunk`.
- `Doc` and `DocBody` carry `storage_tier`; `DocBody.body` is `Option<String>`.
- `POST /documents/{id}/tier` with `{"tier": "..."}`.
- `retention_rule` + `RetentionRule` / `RetentionRuleDraft`, `list_retention_rules`,
  `replace_retention_rules`, `retention_users` on both backends.
- `server/src/retention.rs`: `apply` (dry-run aware, most-aggressive-first,
  forward-only, counts `NotEmbedded` as skipped) and `Worker` on
  `MEM2_RETENTION_INTERVAL_SECS` (default 3600 s).
- `GET`/`PUT /api/retention` and `POST /api/retention/apply?dry_run=1|0`,
  session-only. The plan originally said `/admin/retention`; it now lives under
  `/api` with the other session-only management routes. A new or upgraded user
  without rules is seeded once with an enabled `ephemeral` ladder (`7d` archived,
  `365d` semantic, `730d` stub); clearing it stays cleared.
- Web: a retention page, a tier badge on the document page, and archive/restore
  actions where the move is simple. Docs and a changeset are included.
- Filters accept several tag labels (`tags` + `tag_mode=any|all`) in search,
  `/documents` and retention rules. Both web editors use a shared tag picker,
  and a retention card pairs one filter with several age→tier steps.

## Choices that were open

- Compression: `flate2` gzip. Bodies at this tier are read rarely, so the
  zstd ratio would not pay for another dependency.
- `archived` does **not** keep a title-only FTS row. Title-only search would
  require a second partial index or a special case in the text leg; the excerpt
  is rebuilt from the compressed body for semantic hits instead.
- The free `chunk.text` removal is left for a separate change (item 3 above).

## Verification

- `cargo test -p mem2 --all-targets` covers the tier ladder on both backends
  (including refusals and verbatim documents), retention apply / dry run /
  idempotency, the HTTP routes, and the API contract.
- `cargo fmt --all -- --check` and
  `cargo clippy -p mem2 --all-targets -- -D warnings` pass.
- `pnpm --dir web run verify` (format check, `svelte-check`, ESLint, production
  build) passes, and the Svelte autofixer reports no issues on the new and
  changed components.
- Docs (`architecture`, `api`, `configuration`, `benchmark`) and the changeset
  are included.
