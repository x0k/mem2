---
title: Architecture
description: "How mem2 is built: request paths, storage, workers and invariants."
---

What the binary is, how a request moves through it, and which invariants the code
enforces. Written against the MVP as implemented; [benchmark](/benchmark/) keeps
the measurements.

## Shape

One executable, one SQLite file, one process:

```text
client (browser extension / CLI / curl)
   │  POST /documents    body text already extracted at the edge
   │  POST /decide       should the extension capture this URL? (metadata only)
   │  GET  /search       text | semantic | hybrid
   │  POST /discover     proxy one web search, store nothing
   ▼
axum router  ──►  auth gate  ──►  handler
   │                                       │
   │  embeds the query (semantic/hybrid)   │  validate + normalise
   │  before touching the database         ▼
   │                              tokio::task::spawn_blocking
   │                                       │  one Arc<Mutex<Connection>>
   ▼                                       ▼
embedding worker  ◄── chunk queue ──  SQLite (WAL)
consolidation     ◄── due reviews ────── ├─ document / chunk  (rows)
   │                                     ├─ document_fts      (FTS5, trigram)
   └─ POST {base}/decisions ────────────►└─ chunk_vec         (vec0, int8[1024])
      (bge-m3 vectors: {base}/embeddings)
```

Two threads carry the whole service: the current-thread tokio runtime (HTTP, the
workers' `.await`s) and the blocking pool (every SQL statement). A 1 vCPU host gains
nothing from more runtime threads while paying for their stacks, so `main` uses
`#[tokio::main(flavor = "current_thread")]`.

`/discover` is the exception to "the server never fetches": it proxies one call to
the configured search endpoint, returns the results, and writes nothing. Capturing
one is still a `POST /documents`. Neither the query nor the result text is logged.

The extension decides whether a page is worth sending; the server only sees the
eventual `POST /documents` (and, for ambiguous pages, a URL/title/readability summary
in `POST /decide`). A page the local gates or decision model rejects is never sent,
so automatic capture does not make the archive a browsing-history log.

The dependency direction is one-way, documented in `server/src/lib.rs`: nothing in the
leaf modules (`store`, `vec`, `chunk`, `url`, `time`) knows HTTP exists. That is why
the unit tests and the benchmark drive the same code the API does, without a
server and without a network.

## Module map

| Module | Responsibility |
| --- | --- |
| `main` | config → database → worker → listener → signal handling |
| `config` | every environment variable, its default and its bounds; `Debug` redacts secrets |
| `schema` | the schema version and embedding contract shared by both backends |
| `sqlite` | SQLite migrations, `PRAGMA` setup, vec0 extension registration, the shared connection, and `SqliteStore` |
| `store` | SQLite implementations of lookups, listing, deletion, queue bookkeeping and tier changes |
| `persistence` | the `Store`, `TextIndex` and `VectorIndex` ports every backend implements |
| `postgres` | `PostgresStore`: the same contract on `sqlx`, its own migrations, `tsvector`/`pg_trgm` and `pgvector` |
| `tier` | the storage ladder: tier order and allowed moves |
| `policy` | the per-user consolidation graph: types, validation, default and evaluation |
| `consolidate` | the retention decision: keep or reduce an encounter to a semantic row |
| `categorize` | the fixed-question labeling job (topic/durability/language) on the `document_job` queue |
| `capture` | validate → normalise → identify → write, in one transaction |
| `chunk` | body normalisation and the ~3500-char chunker with ~300-char overlap |
| `url` | URL helpers: the `domain` filter; canonicalisation lives in the shared `urlcanon` crate |
| `search` | the three search legs, filters, RRF fusion, grouping by document |
| `vec` | int8 quantisation, vec0 insert/KNN |
| `embed` | OpenAI-compatible client, retry policy, the background worker |
| `discover` | the `/discover` proxy: `SearchSource` trait, `HttpSearch`, validation |
| `decide` | URL-only `/decide` request/response, confidence short-circuit, fail-open |
| `http` | routes, auth, JSON shapes, limits — a translation layer and nothing else |
| `ui` | the built SvelteKit SPA in `web/dist`, embedded by `server/build.rs` |
| `time` | one fixed-width UTC timestamp format, used as a sortable key |

## The database

`SCHEMA_VERSION = 16`, recorded in `PRAGMA user_version` and mirrored in
`meta(key, value)` for humans (`sqlite3 data/mem2.db 'select * from meta'`). Each
migration runs in one transaction. The migration list describes the schema the
current build creates; it is not a record of every historical iteration. The
`document_url` partial index exists because measurement showed capture cost
growing with corpus size (see [benchmark](/benchmark/)). Migration 4 adds
`document.external_id` and a unique partial index on `(user_id, external_id)`,
backfilling only the newest row per URL so pre-dedupe duplicates cannot collide.
Migration 5 adds the storage tiers (see below); 6 adds retention rules and 7
their seed marker (both retired by 11); 8 moves the tag queue from columns on
`document` to `document_job`; 9 adds `document.summary` and queues the `summary`
stage; 10 adds the encounter columns (`seen_count`, `last_seen_at`,
`consolidate_after`) and the `document_event` table; 11 restores former
`archived` bodies to `full` and drops tagging and retention entirely; 12 removes
the unused event table; 13 adds `consolidation_policy` for the per-user graph;
14 adds the capture quality columns (`quality_root`, `quality_chars`,
`quality_link_density`, `quality_paragraphs`); 15 seeds a
`consolidation_policy` row per user; 16 adds `document_category` and queues a
`categorize` job for every prose document still at `full`.

Pragmas at open: `journal_mode = WAL`, `synchronous = NORMAL`, `foreign_keys = ON`,
`busy_timeout = 10 s`.

Storage sits behind the traits in `persistence.rs`, so HTTP handlers, the
workers and `capture` are written once against `Arc<dyn Store>`. The traits are
`async_trait` rather than native `async fn` because they are used as trait
objects. `SqliteStore` runs the synchronous SQLite code on the shared
connection; `PostgresStore` mirrors the same tables and methods on a `sqlx` pool,
with its own migration table. Postgres text search combines `tsvector`
ranking with `pg_trgm` substring matching, and vectors live in a `halfvec` column
with an HNSW cosine index. Queue claims take `FOR UPDATE SKIP LOCKED` there; the
`document_seq` and `body_hash` guards that protect a worker from writing over a
recapture are identical on both backends.

- `document` — one row per captured item. `id` is a UUIDv7 text primary key;
  `seq` is a monotonic integer from the `sequence` table and is **the join key**
  used as both the FTS5 rowid and vec0's `document_seq`. `body_hash`, `captured_at`
  and `domain` are indexed for identity and filter paths, and a unique partial
  index on `(user_id, external_id)` makes a client key one document. `storage_tier`
  names how much is kept; `body` is empty once the text has been dropped.
  `summary` is the one-line gist written while the body was available; it stays at
  every tier.
  `seen_count` and `last_seen_at` record re-encounters; `consolidate_after` is
  the review deadline the consolidation worker reads (NULL means settled).
- `document_job` — one queue row per `(document_id, kind)`: `status`, `attempts`,
  `next_attempt`, `error` and the `body_hash` claimed for the stage. The summary
  stage is kind `summary`; a future stage is another kind rather than another four
  columns on `document`. `(kind, status, next_attempt)` is the claim index, and the
  FK cascades on delete.
- `document_category` — the labels the `categorize` job assigned: one row per
  `(document_id, kind)` with `kind` one of the fixed `topic`/`durability`/
  `language` questions and `label` the chosen variant. Replaced wholesale on
  every refresh and every successful categorization, kept at every tier like
  the summary, and indexed by `(kind, label)` for the `?category=` filter.
- `chunk` — one row per chunk, `status` doubles as the embedding queue
  (`pending → running → embedded`, `running → failed → dead` at 8 attempts).
  Keeping the queue beside the text avoids a second copy of every chunk and makes
  "what still needs work" one indexed scan.
- `sequence` — the `doc` counter. A table rather than `sqlite_sequence` because it
  must survive FTS/vec0 churn and be bumped inside the capture transaction with one
  `UPDATE … RETURNING`.
- `idempotency` — `Idempotency-Key → document_id` plus the stored response, so a
  retried POST replays instead of creating a second document.
- `document_fts` — FTS5, `tokenize = 'trigram'`. Only `body` and `title` are
  indexed; `document_id`, `domain`, `source_type`, `captured_at` are `UNINDEXED`
  payload, so a query filters and projects with no join.
- `chunk_vec` — sqlite-vec `vec0`: `chunk_id INTEGER PRIMARY KEY`,
  `document_seq integer`, `embedding int8[1024] distance_metric=cosine`.
- `consolidation_policy` — exactly one row per user: `pipeline` (JSON) and
  `updated_at`, cascading on user delete. The row is seeded with the built-in
  default when the user is created, so readers never synthesise a fallback;
  resetting writes the default back over it.

### Storage tiers

Disk use is dominated by the trigram FTS index, so keeping every memory fully
indexed forever is the expensive default. A document moves along a monotone
ladder; each step only removes data.

| tier | body | FTS | chunk geometry | vectors |
| --- | --- | --- | --- | --- |
| `full` | plain | yes | yes | yes |
| `semantic` | gone | no | yes | yes |
| `stub` | gone | no | no | no |

- `semantic` keeps the gist, chunk geometry and vectors. A search hit still
  finds the source by meaning, even though the body is gone; only a fresh
  capture brings the text back.
- `semantic -> stub` is the one move out of `semantic`, and it discards the
  vectors too. Keeping the chunk rows through `semantic` keeps `chunk.id`
  stable, so `chunk_vec` cannot attach a stale vector to a reused rowid.
- A document may only drop its text index when every chunk already has a vector
  and a gist exists; otherwise it would have no searchable surface left.
  Consolidation retries later instead. A chunkless (verbatim) document stays at
  `full`: it has no vector leg to find it, and the worker settles it as-is
  without running the graph.
- The embedding worker only claims `full` documents. A recapture resets the row
  to `full`, since it writes a new body and a new `seq`.

No route moves a document by hand. Consolidation is the only path down the
ladder, and deletion — by explicit user action, or by a `remove` node in the
graph — is the only way off it entirely.

### Encounter review and consolidation

Capture stores the full body and makes the row due for review. On the next worker
pass the user's graph runs, and it can keep the text, settle at a pointer with the
title, URL, gist, chunks and vectors intact, or defer the row for another review.
The worker runs every `MEM2_CONSOLIDATE_INTERVAL_SECS` and is on unless
`MEM2_CONSOLIDATION=0`.

The decision is a per-user graph stored in `consolidation_policy` and edited on
the **Retention** page. Its node kinds are deliberately few:

| node | what it does |
| --- | --- |
| `entry` | the single start; runs at every review (the first after capture, and again after each defer) |
| `domain` | branches on the captured host and its subdomains |
| `url` | branches on substrings of the URL past the host (path and query), case-sensitively |
| `source` | branches on the capture source type |
| `category` | branches on a label the categorization job assigned (`categoryKind` + `categoryLabels`); missing labels take the `else` edge |
| `readability` | branches on the readability numbers reported at capture (root element, characters, link density, paragraphs), using the same rule as the extension's capture gate |
| `visits` | branches on `seen_count`: at least N captures, or fewer |
| `age` | branches on whole days since the first or last capture |
| `model` | asks the decision model one closed question and branches on `keep`, `demote` or `unsure` |
| `settle` | terminal: settle at `semantic` (pointer keeps gist and vectors) or at `stub` (chunks and vectors discarded too), per its `settleTo` setting |
| `remove` | terminal: delete the document entirely — row, body, chunks, vectors and gist; the explicit forget, with no gist/vector guard |
| `defer` | keep the text and run the graph again after N days |

The built-in default starts at `age(last capture, 7 days) → settle (semantic)`, with an
`else` edge to `defer(7 days)`. Chunkless (verbatim) captures never reach the graph:
the worker settles them as-is at `full`, because there is no index to downscale. Age is therefore the retention gate, and it lives in the
graph rather than in server configuration: there is no separate holding period
for the server to apply, so the graph cannot disagree with itself. A row reviewed
before it is seven days old keeps its text and is checked again when the gate
passes. A `defer` terminal always re-enters at the entry node, so pair it with a
check that changes over time (age or visit count) or it will defer forever. A
`settle` decision closes the row permanently. There is no separate "keep forever"
terminal: holding text is a `defer` with a long delay, which keeps the choice
visible in the graph and editable later.

`age` can measure from the first capture or the last. The last-capture basis is
the default, so a recapture moves the row back under the age gate; the
first-capture basis answers a different question ("how old is this memory?") and
is stable across re-encounters. The built-in policy uses the last-capture basis
and does not consult visit frequency.

A `readability` node applies the extension's capture-gate rule to the numbers
stored at capture: a page extracted from a `main`/`article` root counts as
readable once it clears the node's character floor; a body-rooted page must
also stay under the node's link-density ceiling and, when short, have enough
paragraphs. Captures that reported no numbers (notes, API captures, rows from
before schema v14) read as not readable, so wire that output deliberately.
A `settle` node's two modes differ only in what survives: `semantic` keeps the
gist and vectors for semantic search, `stub` keeps title, URL and — when one
was written before the text went — the gist only.
Settling is refused for chunkless verbatim captures in either mode, and so
is removing them by graph, for the same reason; explicit deletion through
the API or UI still works for them.

Edges are named by output handle, so a conditional node must wire every handle
it exposes. A model node chooses what the model may see: metadata only; metadata
and the gist; or metadata, gist and a capped body excerpt. Its prompt adds
guidance to fixed instructions, and its labels stay fixed, so a model cannot
invent a new action. A model failure or a missing model keeps the text
without following the `unsure` edge; only a genuine `unsure` answer follows
it, and an unconnected `unsure` output keeps the text, which is the safe
direction.

A user can hold a domain, source type, visit count or age at full text with a
long `defer`, add a model review, or defer a branch, without changing any
other document's treatment.

A graph that contains a `category` node also waits outside the graph: while a
document's `categorize` job is still pending, running or failed, the worker
defers the review by minutes rather than branching on labels that do not exist
yet (a missing label would otherwise read as a genuine `else`). Graphs without
a `category` node are unaffected, and with `MEM2_CATEGORIZE=0` the wait is
skipped entirely, so disabling the job cannot freeze an archive at `full`.
The labels are also part of every `model` node's state, at every input level,
so a model review branches on the same fixed vocabulary for free.

Two safety rules stay outside the graph because they are not preferences:

- A prose row without a gist retries soon; a pointer with no summary is not
  findable later.
- A chunkful row without complete vectors retries soon; `semantic` would
  otherwise leave it with no searchable surface.

A `remove` node is exempt from both rules: it deletes the row outright, so
there is no pointer left for a missing gist or incomplete vectors to make
invisible. Gating removal on a gist would make the explicit forget
unreachable for exactly the rows (gistless, unembedded) it exists to clear.
The delete is seq-guarded against the claimed snapshot, like a tier move,
so a re-capture between claim and decision is never removed on stale
evidence.

A chunkless (verbatim) capture has no gist and no vectors by design, so those
checks do not apply to it; the worker settles it without running the graph. It is
never demoted or removed by the graph, even wired to a `settle` or `remove` node:
a pointer would have no full-text row and no vectors, so search could not find
it, and verbatim bytes are kept exactly as captured.

Every new capture marks the row due again, and the worker reviews it on the next
pass; the age node then sees the new last-capture time, so a source still in use
is never downscaled mid-use. Settling a row sets `consolidate_after` to NULL; a
policy `defer` sets it to now plus the node's delay. The partial index therefore
scans pending rows, not the whole archive. Recency re-opens review automatically;
`seen_count` and both age bases are available to the graph, but the built-in
policy ignores visit frequency.

### Two virtual-table rules that cost real debugging time

`vec0` and FTS5 are virtual tables, and neither accepts the usual upsert:

- Every int8 vector must be wrapped in SQL: `… VALUES (?, ?, vec_int8(?))` and
  `WHERE embedding MATCH vec_int8(?)`. A raw bound blob fails with *"a float32
  vector was provided"*.
- `vec0` supports no `ON CONFLICT` of any kind; replacing a vector is `DELETE` then
  `INSERT` (`vec::upsert`). FTS5 rejects it too, so `store::insert_rows` does
  `DELETE FROM document_fts WHERE rowid = ?1` before the plain insert.
- `vec0` 0.1.9's parsers only accept the type spellings `integer`/`int`/`text` for
  primary keys and metadata columns — `bigint` fails to parse and the `CREATE`
  errors.
- The extension is registered once through `rusqlite::auto_extension`, in a
  `OnceLock`, before any SQL runs. That also covers the connections SQLite opens
  internally for `VACUUM` and `backup()`. The Nix `sqlite3` CLI has no `vec0`
  module, so vec0 behaviour can only be probed from Rust — which is what
  `sqlite::verify_vec` does at every start (insert, read back, delete a probe
  vector) before the service accepts traffic.

### Model pinning

`meta` stores `embedding_model` and `embedding_dim`. At startup `sqlite::open`
refuses a database whose stored values differ from the running configuration: a
different model or width makes every stored similarity score meaningless, and the
failure mode people would otherwise see is silently bad search results. There is no
re-embedding command yet; the answer is a fresh `MEM2_DB`.

## Capture path

`POST /documents` with
`{"body": …, "title": …, "url": …, "external_id": …, "processing": …, "source_type": …}`.
The server **never fetches `url`** — it is provenance only, which is the whole
reason this service fits a 1 GB box (no crawler, no headless browser).

1. Parse. `Idempotency-Key` from the header wins over the body field (≤ 200 chars).
   `external_id`, when present, is trimmed, case-sensitive and ≤ 2048 bytes.
2. `capture::prepare` on the blocking thread: for prose, collapse whitespace; for
   verbatim, keep the bytes exact. Enforce `MEM2_MAX_BODY_BYTES`, store the URL as
   sent, derive the domain from an http(s) host, validate `source_type` against
   `note|web|video|document|other`, trim the title to 500 chars.
3. Identity, in this order:
   1. `Idempotency-Key` → replay the recorded response (`matched_by: idempotency_key`);
   2. `external_id` → look it up for this user. Same key and same `body_hash` is a
      duplicate (`external_id`) and bumps `seen_count`; a different body refreshes
      in place with the same `id` and a **new `seq`** (`external_id`). Keyed
      captures never consult the content hash;
   3. `body_hash` → only when no `external_id` was sent; duplicate, nothing written
      (`content_hash`), and `seen_count` is bumped;
   4. otherwise insert (`none`) with a new `id` and `seq`.
4. Chunk (`prose` only: ~3500 chars target, ~300 overlap, ≤ 512 chunks, UTF-8-safe
   cuts), insert `document` + `chunk` rows + one FTS row keyed by `seq`, all inside
   one transaction together with the idempotency record. A retry after a crash can
   therefore never see half a capture. `verbatim` writes the document row only,
   `word_count = 0` and creates no chunk or FTS row, so it has no search surface.
   Every real encounter—insert, duplicate or refresh—also marks the row due for
   review; an idempotent replay does not, because a retried POST is one encounter.
5. `state.wake.notify_one()` when the capture queued new chunks (a replay, a duplicate
   or a verbatim write queued none), so the worker starts a batch immediately instead
   of after its idle poll.

Response: `201` when storage created a document, `200` when it did not — a duplicate,
an in-place refresh, or an idempotent replay (which answers with the code the original
capture got, so a retry is indistinguishable from the request it retries). Body:
`{id, seq, status, chunk_count, word_count, duplicate, matched_by, embedded}`, where
`status` is `created | duplicate | updated` and `matched_by` is
`none | external_id | content_hash | idempotency_key`. `embedded: true` with
`chunk_count: 0` is the verbatim case (0 of 0 chunks embedded).

`GET /documents` (newest first, `limit` ≤ 200, narrowed by the same
`source_type`, `domain`, `since`, `until`, `external_id` and `url` filters as
`/search`),
`GET /documents/{id}` (with the body), `DELETE /documents/{id}` (one transaction: chunk rows, their vec0 vectors via
`store::delete_chunk_rows`, the FTS row, the idempotency records, the document row) and
`POST /admin/requeue` round out the surface. `requeue` is the blunt instrument:
every non-`pending` chunk goes back to `pending` with its attempt counter cleared and
the vector index is emptied. It rebuilds the index for the **same** dimension — a
dimension change is refused at startup (`verify_vec`) and needs a fresh `MEM2_DB`.

## Search path

`GET /search?q=…&mode=hybrid|text|semantic&limit=&offset=&source_type=&domain=&since=&until=&external_id=&url=`
— and the same fields as JSON via `POST /search`.

Three legs, one answer:

- **text** — FTS5 with the `trigram` tokenizer, so a query is a substring search.
  That is what a person typing half a remembered sentence actually wants, and it
  needs no embeddings. Ranking is `bm25(document_fts, 1.0, 2.0)` (title weighted
  higher); context comes from `snippet(document_fts, 0, '', '', ' … ', 64)`. 64 is
  FTS5's hard maximum (the argument must be > 0 and <= 64) and, since a trigram token
  is three characters, it is roughly 200 characters of context: anything narrower
  chops words in half. Even at 64 the budget is counted in three-character tokens, so
  the excerpt still ends mid-word (`… he sensorless cas … `) and `trim_snippet` pulls
  each cut end back to a word boundary — widest trim first, and never one that would
  drop a query term the original excerpt contained. Terms are quoted as phrases; terms
  shorter than 3 characters are dropped, because the trigram index cannot answer them.
- **semantic** — `vec0` KNN over int8 vectors, top 50 chunk candidates
  (`SEMANTIC_CANDIDATES`). Cosine distance, so int8 rounding of unit-length vectors
  does not drift the ranking.
- **hybrid** (default) — reciprocal rank fusion, `1 / (60 + rank)`, grouped by
  `document.seq`. RRF instead of mixing scores because bm25 is corpus-dependent and
  cosine distance is absolute: rank is the only thing they share. Grouping matters —
  a long page is many chunks, and a result list where one document takes eight of
  ten slots is a leak from the chunker, not a search result.

The query embedding is the only network call in the request path, and it happens
**before** the connection mutex is taken, bounded by `MEM2_SEARCH_TIMEOUT_SECS`
(10 s, deliberately shorter than the 25 s request budget). If it fails: semantic
search answers 503, hybrid answers from full text with `degraded: true` and a
`notes` entry — a degraded answer is never mistaken for an empty archive.

Filters are applied in SQL where possible and re-checked in Rust after KNN
(`vec0` can only filter by metadata equality), so `source_type`/`domain`/`since`/
`until` mean the same thing in every mode.

Each hit carries both the text around the match (or a chunk preview when only the
semantic leg found it) and the document's stored `summary`. A document whose text
is gone has an empty `snippet`; the fallback to `summary` is the client's choice,
not part of the ranking.

Related documents (`GET /documents/{id}/related`) reuse the semantic leg with
the document itself as the query: its stored chunk vectors (read back through
`chunk_vec`, ordered by chunk ordinal) each run a KNN, grouped by document and
scored by the closest chunk pair, kept only within cosine distance 0.7
(`MAX_RELATED_DISTANCE`). Queries are capped at 16 evenly spaced chunks
(`sample_vectors`) so a long document's page load stays bounded, and each
query examines the candidates plus the document's own vector count, because
`vec0` cannot exclude a `document_seq` in the KNN prefilter — the self hits
are dropped in Rust instead. No embedding call happens on this path, which is
why a `semantic`-tier document (vectors kept, text gone) still relates, and
why a document with no vectors answers empty rather than degraded.

### Timestamps

Every timestamp is `YYYY-MM-DDTHH:MM:SS.mmmZ`, fixed width, UTC. That makes
`captured_at` comparisons chronological as plain text, which is what the `since`/
`until` filters do. A bare `until=YYYY-MM-DD` is expanded to `T23:59:59.999Z` so
"until Tuesday" includes Tuesday.

## Embeddings

`OPENAI_BASE_URL` + `OPENAI_API_KEY`, `POST {base}/embeddings` with exactly
`{"model": "bge-m3", "input": [ … ]}` — no `dimensions`, no `encoding_format`. Those
are OpenAI extensions; a self-hosted bge-m3 gateway rejects them, and asking the
upstream to truncate vectors is how an index quietly fills with vectors that do not
match the model's own geometry. Response `data` is sorted by `index` rather than
trusted to arrive in input order.

Vectors are quantised with `vec::quantize`: L2-normalise, ×127, round, clamp to
[-127, 127]. A zero or NaN vector becomes all zeros rather than poisoning the index.
Storage is 1024 bytes per chunk instead of 4096.

The worker is one task on the same runtime: claim a batch
(`MEM2_EMBED_BATCH`, default 32), embed, quantise, write vec0, mark `embedded`. On a
batch failure it retries per item, then applies backoff
`5 / 15 / 60 / 300 s` with deterministic jitter (`(chunk_id % 7) × (base/10)`, floor
1 s) so a restart does not synchronise every stuck chunk. A chunk is `dead` after 8
attempts. Idle poll 1 s, busy 250 ms. At startup `store::reset_running` requeues
whatever a previous process left `running`, because `claim_chunks` only takes
`pending` and `failed`.

Without `OPENAI_API_KEY` the service starts anyway, captures, and answers full-text
search; semantic search is disabled, chunks stay `pending`, and the reason is logged
once at startup. The worker is not started at all in that case — otherwise it would
spend all 8 attempts on every chunk and mark the corpus `dead` for nothing.

## Discover

`POST /discover` takes `{"query": …, "max_results": 5}` (1–20) and proxies one call
to `{OPENAI_BASE_URL}/search`, returning `{query, results: [{title, url, content,
score}], took_ms}`. It writes nothing, has no cache, and deliberately logs neither
the query nor the result text. Failures are explicit: `503` without a key, `502` for
an upstream error or unreadable response, `504` when the proxy times out. Discover
lives on the search page (`/`), off by default: when enabled it runs for the same
query as the memory search, and its results are listed after the memory cards (or
beside them, in the two-column layout) with a per-result **Capture** button, which
is an ordinary `POST /documents` with the result's `content`, `title` and `url`.

Summaries are a background job on the same runtime. A prose capture queues a
`summary` row in `document_job`; the worker claims one at a time (`running`,
attempts incremented in the claim transaction), sends the title, URL and first
`MEM2_SUMMARY_MAX_CHARS` characters to `{base}/chat/completions`, collapses the
answer to one line and stores it in `document.summary` in the same transaction
that marks the job done. The same claimed-`body_hash` guard applies, so a refresh
during the call discards the stale answer. Failures back off `30 s / 2 min /
10 min / 30 min` and the job is `dead` after 5 attempts. Verbatim captures and
documents without text start `skipped`; moving to `semantic` or `stub` marks a
still-pending summary job `skipped`, because the text is gone, while a summary
already written survives every tier. At startup `store::reset_running_jobs`
requeues claims interrupted by a crash, just as `reset_running` does for chunks.

Summaries never block capture or search. Without `OPENAI_API_KEY`, no summary is
produced, and consolidation keeps the text rather than reducing a document with
no gist.

A summary is a display fallback and the gist consolidation preserves, not an
index: it is never written to FTS and never embedded. `/search` returns it as its
own `summary` field beside `snippet`, and the client chooses what to show when a
hit has no excerpt left.

Categorization is the same shape of job under kind `categorize`, through the
`/decisions` proxy instead of chat completions: one call asks the three fixed
questions (`topic`, `durability`, `language`), the worker stores the chosen
labels in `document_category` under the same claimed-`body_hash` guard, and
the labels survive every tier. The vocabulary is fixed server-side — unlike
the retired per-user taxonomy, there is nothing to edit, rename or orphan:
changing a label set is a release, not a settings page. `/search` and
`/documents` return the labels as `categories` and accept a repeatable
`category=kind:label` filter (OR within a kind, AND across kinds); hits show them as
chips. Without `OPENAI_API_KEY`, or with `MEM2_CATEGORIZE=0`, documents stay
uncategorized and only a `category` retention node's `else` edge ever fires.

## Capture decisions

Automatic capture is a policy question, and the browser answers most of it without
the server: user filters, optional site lists uploaded by the user, a
readability gate and the visit bucket. No site list is bundled. `POST /decide`
is the second stage for candidates that survive those gates.

Privacy shaped the request: it carries the URL (query string and fragment removed),
the title, the source type and the readability numbers. It does not carry page text,
so an article is not uploaded just to ask whether it is worth keeping. Site
adapters are trusted and skip `/decide` entirely; a YouTube video, for example, is
already known to be durable content.

`MEM2_CAPTURE_DECISIONS` controls how much the server asks the model:

- `off` — never call it; the route answers `unsure` and the local gates win;
- `ambiguous` — answer confidently classified pages (`article`/`main`, enough text,
  low link density, trusted adapters) without a model call, and ask about the rest;
- `all` — ask about every candidate.

The model answers one closed question (`capture`: `keep` / `skip` / `unsure`)
through the same decisions proxy. An unknown label becomes
`unsure`, not a new action. Only an explicit `skip` stops a capture. A missing key,
disabled endpoint, timeout or upstream error returns `degraded: true` and `unsure`:
a decision outage must not silently stop the extension. `MEM2_DECIDE_TIMEOUT_SECS`
(default 8) keeps the waiting browser from hanging.

## HTTP surface

| Route | Auth | Purpose |
| --- | --- | --- |
| `GET /health` | open | version, schema version, model/dim, counts, public OIDC settings |
| `GET /`, SPA routes | open | the bundled SvelteKit app; unknown non-API paths get its shell |
| `GET /_app/{path}` | open | hashed SvelteKit assets embedded in the binary |
| `POST /documents` | auth | store a document |
| `GET /search`, `POST /search` | auth | text / semantic / hybrid |
| `POST /discover` | auth | proxy one web search, persist nothing |
| `POST /decide` | auth | classify one candidate from URL, title and readability numbers; closed label |
| `GET /documents` | auth | list, newest first, `limit` ≤ 200, same filters as `/search` |
| `DELETE /documents` | auth | remove the caller's whole archive |
| `GET /documents/{id}`, `DELETE /documents/{id}` | auth | read (with body) / remove |
| `GET /documents/{id}/related` | auth | closest other documents by chunk embedding, from stored vectors; `limit` ≤ 20 |
| `POST /api/session` | open | exchange `MEM2_TOKEN`, an OIDC JWT or a forward-auth identity for a server-side session; API keys are rejected |
| `GET /api/session` | open | rotate and return the CSRF token for an existing session |
| `DELETE /api/session` | open | delete the session row and clear the cookie |
| `GET /api/keys`, `POST /api/keys`, `DELETE /api/keys/{id}` | session | list, mint and revoke API keys |
| `GET /api/me` | auth | current principal and auth mode |
| `POST /admin/requeue` | auth | requeue failed chunks |

Auth has three modes behind one `Authenticator` producing a `Principal`:
`static` compares `MEM2_TOKEN` in constant time via `subtle::ConstantTimeEq`
(the `Bearer` scheme is required); `oidc` verifies a JWT against the issuer's
discovered JWKS with `iss`, `aud` and `exp` checked; `forward-auth` accepts
Authelia's `Remote-User` header only from the
socket peers in `MEM2_TRUSTED_PROXIES`. When the configured mode rejects a
bearer token that starts with `mem2_`, the middleware falls back to the API-key
lookup (which filters revoked keys), so one mechanism serves scripts and the
browser extension in every mode. `/health` and the UI are open so a reverse
proxy can probe and a person can reach the page before logging in, and
`/health` reports the active `auth_mode` plus the public OIDC issuer and client
id the SPA needs for PKCE.

The SPA never stores a token in `localStorage` or `sessionStorage` (apart from
the short-lived PKCE verifier and state). It posts `MEM2_TOKEN` or an OIDC JWT to
`POST /api/session`; that route uses the configured `Authenticator` only, so an
API key is rejected. The response sets an opaque session id in an `HttpOnly;
Secure; SameSite=Strict` cookie and returns a CSRF token in the body. The
`web_session` row stores SHA-256 hashes of both the session id and the CSRF
token, the owning user, an absolute `expires_at` and a `last_seen_at` idle clock
(`MEM2_SESSION_IDLE_SECS`, default 12 hours; `MEM2_SESSION_MAX_SECS`, default 30
days). A static-mode session also stores a fingerprint of `MEM2_TOKEN`, so
rotating the token invalidates it. `GET /api/session` rotates the CSRF token for
an existing session; `DELETE /api/session` deletes the row and clears the
cookie.

`require_auth` resolves an explicit `Authorization` header first (configured
mode, then the API-key store), and only then the session cookie: a bad bearer is
never rescued by a good session. Unsafe session requests must echo the session's
CSRF token in `X-Mem2-CSRF`; the server hashes the header and compares it to the
stored hash in constant time. Bearer clients are exempt because a browser does
not attach them automatically. Forward-auth requests without a session are
safe-only; the SPA bootstraps a session (`POST /api/session` with no bearer)
before mutating. A cross-site form cannot set the header, and a cross-site fetch
would need a CORS preflight the server does not grant. `/api/keys` sits behind
`require_session`, so a client key cannot list, mint or revoke keys.

Middleware: `RequestBodyLimitLayer(cfg.max_body_bytes)`,
`TimeoutLayer::with_status_code(cfg.request_timeout)`, `TraceLayer`. No
`catch-panic` layer: a panic in a handler closes the connection and is visible in
the trace, which is better than pretending it was a 500. `MEM2_CORS_ORIGINS` is an
exact-origin allowlist (no wildcards); empty means same-origin only, which is all the
bundled UI needs. When set, it is applied as a `CorsLayer` with credentials and the
`X-Mem2-CSRF`, `Authorization`, `Content-Type` and `Idempotency-Key` headers allowed.
Every response also carries `Content-Security-Policy`,
`X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`,
`Referrer-Policy: no-referrer` and — except for the hashed `/_app/immutable/`
assets — `Cache-Control: no-store`, so private notes do not linger in a browser
or proxy cache.

## Error handling and logging

Handlers return `ApiError` — `{error, message}` JSON with a status code chosen by
the layer that understood the failure: validation problems are `400`/`413` from
`capture::CaptureError` and `search::SearchError::Invalid`, unavailable embeddings is
`503`, anything else is logged with `tracing::error!` and answered as a generic `500`
so internal messages never leak to a client.

`RUST_LOG` drives `tracing-subscriber`; the default is
`info,mem2=info,tower_http=info,reqwest=warn`. Startup logs name variables and
counts, never values: `OPENAI_API_KEY` and `MEM2_TOKEN` are never printed, and
`Config`'s `Debug` renders them as `<N chars>`.

## Shutdown

SIGINT/SIGTERM → stop accepting → let the worker notice the `watch` channel →
`PRAGMA wal_checkpoint(TRUNCATE)` so the next start does not replay the WAL.

## Design decisions

Why this engine, in the terms of the host it runs on. Milestone 1 was a different
one: Copal (a pre-release TypeScript memory engine) plus Postgres/pgvector in
Docker. It worked — edge capture, idempotent replay, full-text search — and it was
replaced.

**Not Postgres, not Copal.** The target is a 1 vCPU / 1 GB VPS, and that stack is
mostly machinery beside the feature:

| | Copal + pgvector | mem2 |
| --- | --- | --- |
| Services to run | 2 containers + a Node runtime | 1 binary |
| Store | Postgres server, volume, `initdb` scripts | one SQLite file |
| Cold start | image build, `db` health, seed, token mint | exec |
| Toolchain | Node + pnpm + TS build | cargo |

Two details made it decisive rather than merely heavy:

1. **Vector width was hardcoded.** Copal's schema declares
   `vector("embedding", { dimensions: 1536 })` (`src/db/schema.ts`) and
   `EMBED_DIM` is metadata, not a knob. The endpoint here serves `bge-m3`, which is
   1024-dimensional, so the pinned model's output does not fit the engine.
2. **The fork was the product.** Staying current with a pre-release engine on a
   pinned commit, for one person's archive, is a maintenance liability out of
   proportion to the feature.

**SQLite + FTS5 + sqlite-vec.** One file, no daemon, no second service to upgrade.
`document_fts` uses FTS5's `trigram` tokenizer, which is substring search — what a
half-remembered sentence actually needs, and something Postgres `tsvector` does not
give without extra work. `chunk_vec` uses `vec0` with exact KNN: at personal scale
(20 000 documents, 31 368 chunks, 30.6 MiB of vectors, search mean 33 ms) an exact
scan is faster than the approximate index would be, and it has no tuning. Both are
extensions compiled into the binary through the `rusqlite` bundled SQLite, so there
is nothing to operate.

**`bge-m3` at 1024 dims, stored as int8.** It is the model the configured gateway
serves; it is pinned, and its name and width are recorded in `meta` so a mismatch is
a startup error rather than silently bad ranking. Float32 would be 4096 bytes per
chunk; `vec::quantize` stores 1024. Because vectors are L2-normalised before
quantisation and the metric is cosine, the rounding error does not reorder results —
which `vec`'s tests check directly rather than assume.

**Capture is edge-only; the server never fetches `url`.** Extraction is what
makes self-hosted memory engines expensive — crawler, headless Chrome, search
daemon, fetch timeouts, anti-bot. Deleting that requirement deletes the whole class.
The client supplies text and the URL is provenance; clients that want a re-captured
page to update the same document send that page's canonical URL as `external_id`
(the extension canonicalises the visited URL, not the page's `<link rel="canonical">`).
The stored snapshot stays searchable after the original page changes or disappears.

**Discovery is a proxy, not a crawler.** `/discover` makes one explicit call to the
configured search endpoint and returns what came back; it stores nothing and logs no
query text. The only write is still a client's `POST /documents`. That keeps the
network surface to two known endpoints (embeddings and decisions/search) and keeps
the property that matters: nothing is fetched or stored on the server's initiative.
The client may capture automatically, but the decision to send a page is made at the
edge, where the user can see and override it.

**The archive is an index of encounters, not a knowledge base.** Each row keeps
identity (URL, title, domain, hashes), the gist, and how often and when it was
seen; full text is a temporary asset that a user's retention policy can drop once
the age check passes. Search always has a surface to answer with, because a
document is never reduced without a gist and complete embeddings.

The project deliberately does not build a custom memory engine: what looked like
a large re-implementation turned out to be chunking (~120 lines), an embeddings
client (~150 lines), three indexed identity lookups, and indexing delegated to two
SQLite extensions. The warning was against rebuilding a product, not against using
an index SQLite already ships.

## Deliberate limits

- No workspaces or multi-tenant isolation beyond the user rows in one archive.
- No server-side fetching, ever.
- No re-embedding command: changing model or dimension means a new database.
- No prune command for `idempotency` (it is one small row per retried capture).
- No destructive migrations: a schema change either upgrades in place or refuses
  to start.
