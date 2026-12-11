---
title: API
description: "HTTP routes, authentication, request fields and response shapes."
---

Every route except `/health`, `/openapi.json`, the SPA shell and its bundled
assets requires authentication. In the default `static` mode that is
`Authorization: Bearer <MEM2_TOKEN>`. Within any mode, an API key minted at
`/api/keys` also works as a bearer token for clients, scripts and the browser
extension. `oidc` takes a JWT and `forward-auth` takes Authelia's `Remote-User`
header from a trusted proxy. `/health` reports the active mode as `auth_mode`.

The bundled SPA uses a server-side session, not a token in web storage.
`POST /api/session` exchanges `MEM2_TOKEN`, an OIDC JWT, or a forward-auth
identity for an opaque session id in an `HttpOnly; Secure; SameSite=Strict`
cookie; the server stores only its SHA-256. API keys are rejected there: a key
is a client credential and cannot create a web session. The response body
carries `csrf_token`, whose SHA-256 is stored in the session row.

Every unsafe request authenticated by the session cookie must echo that token in
`X-Mem2-CSRF`. Bearer requests are exempt because a browser does not attach them
automatically. A forward-auth request without a session is safe-only; the SPA
bootstraps a session before mutating. `GET /api/session` rotates and returns a
fresh CSRF token for an existing session, and `DELETE /api/session` deletes the
row and clears the cookie. Sessions expire after an idle period
(`MEM2_SESSION_IDLE_SECS`, default 12 hours) or an absolute lifetime
(`MEM2_SESSION_MAX_SECS`, default 30 days). In `static` mode a session is bound
to a fingerprint of `MEM2_TOKEN`, so rotating the token signs every browser out;
OIDC and forward-auth sessions have no comparable shared secret.

`/api/keys` is session-only: a leaked client key cannot mint or revoke other
keys. Scripts and the browser extension keep using `Authorization` directly.

The SPA is served at `/`; client-side routes (`/document/{id}`, `/retention`,
`/account`, `/auth/callback`) fall back to the same shell, so a deep link or a
reload works.
`/keys` redirects to `/account`. Unknown API and asset paths still answer `404`.

| Route | Purpose |
| --- | --- |
| `POST /documents` | Store a document. `201` created, `200` updated or duplicate. Supports `Idempotency-Key`. |
| `GET /search`, `POST /search` | `q`, `mode=text\|semantic\|hybrid`, `limit`, `offset`, `source_type`, `domain`, `since`, `until`, `external_id`, `url`. |
| `POST /discover` | `{"query": …, "max_results": 5}` → web results, stored nowhere. |
| `POST /decide` | `{"url": …, "title": …, "quality": …}` → `keep`/`skip`/`unsure`; used by automatic capture. URL-only: no page text is sent. |
| `GET /consolidation` | The caller's retention graph. |
| `PUT /consolidation` | `{"pipeline": …}`: validate and store a retention graph. |
| `DELETE /consolidation` | Reset the stored graph to the built-in default. |
| `POST /consolidation/reset-reviews` | Make every deferred review due now (future `consolidate_after` becomes now); settled documents are untouched. Returns `{"reset": n}`; session-only. |
| `GET /documents` | List newest first. Takes the same `source_type`, `domain`, `since`, `until`, `external_id`, `url` and `category` filters as `/search`, plus `limit` and `offset`. |
| `GET /documents/{id}` | One document, with body (when still stored) and `storage_tier`. |
| `GET /documents/{id}/related` | The caller's documents closest to this one by chunk embedding, closest first. Optional `limit` (default 5, max 20). Answered from stored vectors — no embedding call. |
| `DELETE /documents/{id}` | Remove it from documents, chunks, vectors and FTS. |
| `DELETE /documents` | Delete every document owned by the caller, with their derived rows; returns `{"deleted": n}`. |
| `POST /api/session` | Exchange `MEM2_TOKEN`, an OIDC JWT, or a forward-auth identity for an HttpOnly session cookie and `csrf_token`. API keys are rejected. |
| `GET /api/session` | Rotate and return the CSRF token for an existing session. |
| `DELETE /api/session` | Delete the server-side session and clear the cookie. |
| `GET /api/keys` | List the caller's keys (never the secret); session-only. |
| `POST /api/keys` | `{"name"}`: mint a key; the response carries `secret` once; session-only. |
| `DELETE /api/keys/{id}` | Revoke a key; the next request using it is rejected; session-only. |
| `GET /api/me` | The identity behind the current credentials and the auth mode. |
| `POST /admin/requeue` | Requeue chunks that are not pending. |
| `GET /openapi.json` | The OpenAPI 3 document for this API, unauthenticated like `/health`. |

## OpenAPI schema

`GET /openapi.json` serves the machine-readable contract for every route
above, generated at compile time from the router and its DTOs — the SPA shell
and its assets are not API operations and do not appear. The same document is
committed at `server/openapi.json` in the repository (regenerate with
`cargo run -q -p mem2 --bin openapi > server/openapi.json` after changing a
route or DTO; a test fails when the two drift). The bundled web UI's and the
browser extension's clients and types are generated from it with Hey API
(`web/src/lib/api-client/`, `extension/src/api-client/`; regenerate with
`pnpm --filter mem2-web run generate:api` and
`pnpm --filter mem2-extension run generate:api`). Security schemes spell out the
three auth modes and the session CSRF header exactly as the auth notes above
describe them; per-route validation that depends on server configuration
(for example `MEM2_MAX_QUERY_CHARS`) is described in words rather than
encoded as a schema limit.

## Store a document

`POST /documents` accepts `body`, `title`, `url`, `source_type`
(`note|web|video|document|other`), `external_id`, `processing` (`prose|verbatim`),
`idempotency_key` and an optional `quality` object
(`{root, chars, link_density, paragraphs}` — the readability numbers a client
such as the extension measured in the page; stored for the retention graph's
`readability` node, with `link_density` required to be between 0 and 1). An
`Idempotency-Key` header wins over the body field.

Identity runs in this order:

1. idempotency key — replay the recorded response;
2. `external_id` — a non-empty client key (≤ 2048 bytes). The same key with new
   content refreshes that document in place; the same key with the same body is a
   duplicate. Keyed and keyless documents are separate namespaces;
3. body hash — only for captures without an `external_id`: the same text is a
   duplicate, changed text is a new document;
4. otherwise insert a new document.

`url` is provenance only. It is stored as sent and never decides where a write
lands; clients that want page identity send the captured URL, canonicalised, as
`external_id`. The server never fetches it.

`processing: "prose"` (the default) normalises whitespace and derives the full-text
index, chunks and embeddings. `processing: "verbatim"` stores the body byte for
byte and derives no indexes at all: no FTS row, no chunks and `word_count = 0`.
Verbatim requires a non-empty `external_id`, because it has no content-hash
fallback.

Response: `201` when storage created a document, `200` when it did not (a
duplicate, an in-place refresh, or an idempotent replay). `matched_by` is one of
`none | external_id | content_hash | idempotency_key`. Errors are
`{"error": "...", "message": "..."}`.

```sh
curl -X POST http://127.0.0.1:8799/documents \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"title":"Brushless commutation","url":"https://example.org/bldc",
       "source_type":"web","external_id":"https://example.org/bldc",
       "body":"three hall sensors, six steps, back-EMF…"}'

# Device settings: exact bytes, no index, stable key.
curl -X POST http://127.0.0.1:8799/documents \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"external_id":"mem2-extension/settings","processing":"verbatim",
       "url":"chrome-extension://abc/options.html","body":"{\"theme\":\"dark\"}"}'

# Read it back by client key; the id then addresses the stored bytes.
curl -H "authorization: Bearer $MEM2_TOKEN" \
  'http://127.0.0.1:8799/documents?external_id=mem2-extension/settings&limit=1'

curl -H "authorization: Bearer $MEM2_TOKEN" \
  'http://127.0.0.1:8799/search?q=how+does+the+controller+switch+windings'
```

The server never fetches `url`; it is provenance only. Extraction happens in
the client, before the request.

## Encounter counting

Every capture is an encounter. A duplicate or in-place refresh of a source
increments `seen_count`, updates `last_seen_at` and pushes the consolidation
deadline forward, so a page still in use cannot be reduced while it is open.

The count is internal bookkeeping: the default policy ignores it, but a `visits`
node can opt into it. There is no client-reported attention endpoint.

## Storage tiers

Every document has a `storage_tier`, and the ladder only moves forward:
`full -> semantic -> stub`.

| tier | keeps |
| --- | --- |
| `full` | plain body, FTS row, chunk geometry, vectors |
| `semantic` | gist, chunk geometry and vectors; no body and no FTS row |
| `stub` | the document row, title, URL and hashes (plus the gist, when one was written before the text went) |

A document may only leave `full` once every chunk has a vector; otherwise
consolidation defers it and retries later. A chunkless (`verbatim`) document is
never demoted or graph-removed for the same reason; the worker settles it
as-is without running the graph. `GET /documents/{id}` returns `"body": null` once the text
is gone; `storage_tier` says which case applies.

Consolidation settles a document at `semantic` when the caller's retention graph
has a `settle` node with `settleTo: "semantic"`: its gist (written while the
text was available), title, URL, chunks and vectors survive, so the source can
still be found and recognised; only the body is dropped. The default graph
settles at age seven days, but a domain,
source type, visit count, age or model review can keep a source at `full`, and a
`defer` node keeps the text for a later review. A document without a gist or with
incomplete vectors is left alone rather than made invisible to search. A branch
may instead end at a `remove` node, which deletes the document entirely — row,
body, chunks, vectors and gist — as the explicit forget: it is not gated on a
gist or complete vectors, because nothing is left to find. No route
moves a document by hand; deletion (explicit, or via a `remove` node) is the
only way off the ladder entirely.

## Retention policy

`GET /consolidation` returns `{"pipeline": …}`. Every user has a stored graph,
seeded with the built-in default when the account is created; `DELETE`
writes that default back over whatever was saved:

```
entry → age(ageDays=7, ageSince=last_capture) → settle(semantic)
                                              → else → defer(deferDays=7)
```

The default makes the age gate explicit and defers a row that is reviewed early.
`PUT` accepts a graph with these node kinds:

| kind | meaning |
| --- | --- |
| `entry` | exactly one start node; the graph runs at every review (the first after capture, and again after each defer) |
| `domain` | branches on hostnames; a subdomain matches its parent |
| `url` | branches on `paths`: substrings matched case-sensitively against the URL past the host (path and query) |
| `source` | branches on `source_type` |
| `category` | branches on the labels the background categorization job assigned: `categoryKind` is `topic`, `durability` or `language`, `categoryLabels` the labels of that kind that match; a document with no matching label (including one not yet categorized) takes `else` |
| `readability` | branches on the capture's reported readability numbers: `minChars` (0 = any), `minParagraphs`, `maxLinkDensity` (percent); `match` is labelled **Readable** |
| `visits` | branches on `visits` (minimum captures): `match` or `else` |
| `age` | branches on `ageDays` since `ageSince` (`first_capture` or `last_capture`): `match` or `else` |
| `model` | asks the decision model and branches on `keep`, `demote` or `unsure` |
| `settle` | terminal: settle at `settleTo` (`semantic`, the default, keeps gist and vectors; `stub` discards chunks and vectors too) |
| `remove` | terminal: delete the document entirely (row, body, chunks, vectors and gist); the explicit forget, with no gist/vector guard — chunkless `verbatim` captures never reach the graph, so they cannot be removed this way |
| `defer` | keep the text and run the graph again after `deferDays` |

Nodes are a tagged union on `kind`: every node carries `{"id", "kind",
"position", …}` plus only the fields its kind reads (a `domain` node carries
`domains`, an `age` node `ageDays`/`ageSince`, and so on — the OpenAPI schema
has one object shape per kind). Graphs stored by older versions, which
serialised every field on every node, still parse: fields a kind does not
declare are ignored, and the graph is rewritten in the tagged form on the
next save. Edges are
`{"id", "source", "target", "sourceHandle"}`. A conditional node must connect
every output it exposes (the branching kinds — `domain`, `url`, `source`,
`category`, `readability`, `visits` and `age` — use `match` and `else`; a
model uses `keep`, `demote` and `unsure`); a terminal has no outputs.
The server validates and normalises the graph, so a hand-written
request cannot store something the worker could not evaluate. `visits` must be
between 1 and 1,000,000, `ageDays` and `deferDays` between 1 and 36,500, and a
`category` node needs a valid `categoryKind` and 1–12 slug `categoryLabels`. A model
node may set `input` to `metadata`, `gist` (the default) or `excerpt`; `prompt`
adds guidance to fixed instructions; `model` overrides the server's decision
model for that node. A model failure or unavailable model keeps the text
without following the `unsure` edge; only a genuine `unsure` answer does.

A `defer` node re-enters the graph at `entry` after its delay. Pair it with a
check that changes over time, such as `age` or `visits`; an unconditional defer
keeps the text indefinitely. There is no separate keep terminal: a long
`deferDays` is how a graph holds text at `full`. `ageSince` defaults to
`last_capture`, the default policy's clock; `first_capture` measures the
memory's age instead.

## Search

`GET /search` and `POST /search` run the same three modes:

- `text` — FTS5 with the `trigram` tokenizer, so the query is a substring
  search;
- `semantic` — vector search over `bge-m3` embeddings;
- `hybrid` (default) — reciprocal rank fusion of both, one result per document.

If the embedding endpoint is unavailable, semantic search answers `503`, while
hybrid falls back to full text with `degraded: true` and an explanatory note.
The response carries `total` plus `counts: {text, semantic, both}` — `total`
split by which leg(s) found each hit, over the full answer set before paging.

Every hit and every document returned by `/documents` and `/documents/{id}`
carries `categories: [{kind, label}]` — the labels the categorization job
assigned (`topic`, `durability`, `language`; empty until it has run). The
`category` filter (repeatable, or an array in a `POST /search` body, or
comma-separated) takes `kind:label` entries such as
`?category=durability:ephemeral&category=topic:technology`. Matching is
faceted: OR within a kind (`topic:technology` or `topic:culture`), AND across
kinds. The kind must be one of the three fixed questions, and an unknown
label simply matches nothing.

## Related documents

`GET /documents/{id}/related?limit=5` answers with
`{"document_id": …, "related": […], "limit": …}`, where each entry is a search
hit: the other document's metadata, its closest chunk's preview as `snippet`
(or `summary` when no text remains), its `categories`, and the pair's cosine
`distance` (`score` is the similarity, `1 - distance`). The document page
shows these as its "Related memories" section.

The queries are the document's own stored chunk vectors, so the route makes
no embedding-endpoint call: it works without an API key once chunks are
embedded, and a `semantic`-tier document still relates through its surviving
vectors. Each other document is scored by its closest chunk pair with this
one — the same grouping semantic search uses — and only pairs within a
cosine distance of 0.7 count as related. Long documents contribute an evenly
spaced sample of at most 16 chunk vectors as queries, so the cost stays
bounded however many chunks a capture produced. A document with no embedded
chunks (`verbatim`, `stub`, or still waiting for the embedding worker)
answers with an empty `related` list rather than an error; a missing
document answers `404`, like `GET /documents/{id}`.

## Keys

`POST /api/keys` returns `{"secret": "mem2_…", "key": {…}}`. The secret is the
only copy: the database stores a SHA-256 hash and a short prefix for display.
A key authenticates as a bearer credential in every auth mode and is checked on
each request, so `DELETE /api/keys/{id}` takes effect immediately rather than at
the next login. Managing keys requires a browser session; an API key cannot list,
mint or revoke keys.

## Discover and decisions

`POST /discover` proxies one web search through the configured OpenAI-compatible
endpoint and returns the results without storing them. A result becomes a
memory only when a client explicitly captures it.

`POST /decide` is the optional second stage of automatic capture. It receives a
candidate's URL (without query string or fragment), title, source type and
readability numbers — never page text — and answers one closed label:
`keep`, `skip` or `unsure`. Only an explicit `skip` stops a capture. A retention
`model` node reuses the same endpoint and proxy settings with its own closed
question; it never shares capture state.

The full request path and internal invariants are in
[architecture](/architecture/).
