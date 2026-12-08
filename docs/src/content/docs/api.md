---
title: API
description: "HTTP routes, authentication, request fields and response shapes."
---

Every route except `/health`, the SPA shell and its bundled assets requires
authentication. In the default `static` mode that is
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

The SPA is served at `/`; client-side routes (`/document/{id}`, `/topics`,
`/labels`, `/account`, `/auth/callback`) fall back to the same shell, so a deep
link or a reload works. `/keys` redirects to `/account`. Unknown API and asset
paths still answer `404`.

| Route | Purpose |
| --- | --- |
| `POST /documents` | Store a document. `201` created, `200` updated or duplicate. Supports `Idempotency-Key`. |
| `GET /search`, `POST /search` | `q`, `mode=text\|semantic\|hybrid`, `limit`, `offset`, `source_type`, `domain`, `since`, `until`, `tags`, `tag_mode=any\|all`, `external_id`, `url`. |
| `POST /discover` | `{"query": …, "max_results": 5}` → web results, stored nowhere. |
| `POST /decide` | `{"url": …, "title": …, "quality": …}` → `keep`/`skip`/`unsure`; used by automatic capture. URL-only: no page text is sent. |
| `GET /tags` | Tag labels and document counts. |
| `POST /tags/rename` | `{"kind", "from", "to"}`: rename a label on every document. |
| `DELETE /tags?kind=…&label=…` | Remove one label from every document. |
| `GET /taxonomy` | The caller's tag kinds and variants, seeded from `MEM2_TOPICS` on first use. |
| `PUT /taxonomy` | `{"kinds": [{"kind", "title", "instructions", "required", "variants": [{"label", "description"}]}]}`: replace the caller's taxonomy. |
| `GET /documents` | List newest first. Takes the same `source_type`, `domain`, `since`, `until`, `tags`, `tag_mode`, `external_id` and `url` filters as `/search`, plus `limit` and `offset`. |
| `GET /documents/{id}` | One document, with body (when still stored), `storage_tier` and tags. |
| `POST /documents/{id}/tier` | `{"tier": "full\|archived\|semantic\|stub"}`: move one document along the storage ladder. |
| `DELETE /documents/{id}` | Remove it from documents, chunks, vectors, FTS and tags. |
| `DELETE /documents` | Delete every document owned by the caller, with their derived rows; returns `{"deleted": n}`. |
| `GET /api/retention` | The caller's age-based rules; session-only. |
| `PUT /api/retention` | Replace the caller's rules with `{"rules": […]}`; session-only. |
| `POST /api/retention/apply` | Apply the rules now; `?dry_run=1` only counts. Session-only. |
| `POST /api/session` | Exchange `MEM2_TOKEN`, an OIDC JWT, or a forward-auth identity for an HttpOnly session cookie and `csrf_token`. API keys are rejected. |
| `GET /api/session` | Rotate and return the CSRF token for an existing session. |
| `DELETE /api/session` | Delete the server-side session and clear the cookie. |
| `GET /api/keys` | List the caller's keys (never the secret); session-only. |
| `POST /api/keys` | `{"name"}`: mint a key; the response carries `secret` once; session-only. |
| `DELETE /api/keys/{id}` | Revoke a key; the next request using it is rejected; session-only. |
| `GET /api/me` | The identity behind the current credentials and the auth mode. |
| `POST /admin/requeue` | Requeue chunks that are not pending. |

## Store a document

`POST /documents` accepts `body`, `title`, `url`, `source_type`
(`note|web|video|document|other`), `external_id`, `processing` (`prose|verbatim`)
and `idempotency_key`. An `Idempotency-Key` header wins over the body field.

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
byte and derives no indexes at all: no FTS row, no chunks, `word_count = 0`, and
the tag worker leaves it at `skipped`. Verbatim requires a non-empty `external_id`,
because it has no content-hash fallback.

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

## Storage tiers

Every document has a `storage_tier`, and the ladder is monotone:

| tier | keeps |
| --- | --- |
| `full` | plain body, FTS row, chunk geometry, vectors |
| `archived` | gzipped body, chunk geometry, vectors; no FTS row |
| `semantic` | chunk geometry and vectors; no body and no FTS row |
| `stub` | the document row, tags and hashes only |

`archived` is reversible: the body is only compressed, so the text and FTS row
come back without re-embedding. `archived -> semantic`, `archived -> stub`,
`semantic -> stub` and any move out of `stub` discard data for good. A document
may only leave `full` once every chunk has a vector; otherwise the move is
`400` and the document stays searchable. A chunkless (`verbatim`) document can
be archived or stubbed but not made `semantic`.

`GET /documents/{id}` decompresses an archived body transparently and returns
`"body": null` once the text is gone. `storage_tier` says which case applies.

```sh
# Compress the text and drop the FTS row, keeping semantic recall.
curl -X POST http://127.0.0.1:8799/documents/$ID/tier \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"tier":"archived"}'

# Restore it (local CPU only).
curl -X POST http://127.0.0.1:8799/documents/$ID/tier \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"tier":"full"}'
```

### Age-based retention

Retention rules let the archive age itself. A rule has a name, an `after_days`
threshold, a `target_tier` (`archived`, `semantic` or `stub`) and the same
filter fields as `/search`/`/documents` (`tags`, `tag_mode`, `domain`,
`source_type`, `since`, `until`, `external_id`, `url`). A document moves when it
matches the filter and its `captured_at` is older than the threshold.

`tags` takes one label, a JSON array, or a comma-separated list in a query
string; `tag_mode` is `any` (default) or `all`. A rule may name at most 64
labels.

A new account starts with one enabled `ephemeral` policy: `7` days to
`archived`, `365` to `semantic`, and `730` to `stub`. Those are ordinary rules,
so `PUT` can replace or clear them; clearing is not undone on the next login.

```sh
curl -X PUT http://127.0.0.1:8799/api/retention \
  -H "cookie: $MEM2_SESSION" -H "x-mem2-csrf: $CSRF" \
  -H 'content-type: application/json' \
  -d '{"rules":[
        {"name":"old reference","after_days":365,"target_tier":"archived",
         "filters":{"tags":["reference","manual"],"tag_mode":"any"},"enabled":true},
        {"name":"forget two-year notes","after_days":730,"target_tier":"stub",
         "filters":{"source_type":"note"},"enabled":true}
      ]}'

# Count what would move; nothing is written.
curl -X POST 'http://127.0.0.1:8799/api/retention/apply?dry_run=1' \
  -H "cookie: $MEM2_SESSION" -H "x-mem2-csrf: $CSRF"
```

`PUT` replaces the whole list atomically (`{"rules": []}` clears it). At most
100 rules are allowed, names must be unique, and `after_days` must be between
0 and 36500. A dry run counts every match without checking embedding coverage;
a real pass may still skip a match, which is what the `skipped` count reports. The background worker runs the rules every
`MEM2_RETENTION_INTERVAL_SECS`; `apply` is the same pass on demand. Rules are
applied most-aggressive-first and only move forward, so a second run is a no-op
for documents already at their target. The response counts `matched`, `moved`
and `skipped`; `skipped` means the move was unsafe (incomplete embeddings, or a
chunkless document asked to become `semantic`), so the document was left as it
was.

Retention is session-only, like key management: a leaked collector key cannot
rewrite archive-wide policy.

## Search

`GET /search` and `POST /search` run the same three modes:

- `text` — FTS5 with the `trigram` tokenizer, so the query is a substring
  search;
- `semantic` — vector search over `bge-m3` embeddings;
- `hybrid` (default) — reciprocal rank fusion of both, one result per document.

If the embedding endpoint is unavailable, semantic search answers `503`, while
hybrid falls back to full text with `degraded: true` and an explanatory note.

## Keys and topics

`POST /api/keys` returns `{"secret": "mem2_…", "key": {…}}`. The secret is the
only copy: the database stores a SHA-256 hash and a short prefix for display.
A key authenticates as a bearer credential in every auth mode and is checked on
each request, so `DELETE /api/keys/{id}` takes effect immediately rather than at
the next login. Managing keys requires a browser session; an API key cannot list,
mint or revoke keys.

Tags written by the tagging worker are derived from the document body and are
replaced whenever it is captured again. The worker asks every kind in the
document owner's taxonomy and accepts only the configured variants, so
`PUT /taxonomy` changes what future captures can become; it does not relabel
existing documents. The taxonomy starts from `MEM2_TOPICS` (the `topic` kind)
plus built-in durability and language kinds the first time a user reads or edits
it.

## Discover and decisions

`POST /discover` proxies one web search through the configured OpenAI-compatible
endpoint and returns the results without storing them. A result becomes a
memory only when a client explicitly captures it.

`POST /decide` is the optional second stage of automatic capture. It receives a
candidate's URL (without query string or fragment), title, source type and
readability numbers — never page text — and answers one closed label:
`keep`, `skip` or `unsure`. Only an explicit `skip` stops a capture.

The full request path and internal invariants are in
[architecture](/architecture/).
