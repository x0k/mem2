# API

Every route except `/health`, `/` and `/app.js` requires authentication. In the
default `static` mode that is `Authorization: Bearer <MEM2_TOKEN>`; a bare token
is also accepted, because clients disagree about `Bearer` in practice. `oidc`
takes a JWT and `forward-auth` takes Authelia's `Remote-User` header from a
trusted proxy. `/health` reports the active mode as `auth_mode`.

| Route | Purpose |
| --- | --- |
| `POST /capture` | Store text. `201` created, `200` updated or duplicate. Supports `Idempotency-Key`. |
| `GET /search`, `POST /search` | `q`, `mode=text\|semantic\|hybrid`, `limit`, `offset`, `source_type`, `domain`, `since`, `until`, `tag`. |
| `POST /discover` | `{"query": …, "max_results": 5}` → web results, stored nowhere. |
| `POST /decide` | `{"url": …, "title": …, "quality": …}` → `keep`/`skip`/`unsure`; used by automatic capture. URL-only: no page text is sent. |
| `GET /tags` | Tag labels and document counts. |
| `GET /documents` | List newest first. |
| `GET /documents/{id}` | One document, with body and tags. |
| `DELETE /documents/{id}` | Remove it from documents, chunks, vectors, FTS and tags. |
| `POST /admin/requeue` | Requeue chunks that are not pending. |

## Capture

`POST /capture` accepts `body`, `title`, `url`, `domain`, `source_type`
(`note|web|video|document|other`) and `idempotency_key`. An `Idempotency-Key`
header wins over the body field.

Dedupe runs in this order:

1. idempotency key — replay the recorded response;
2. content hash — duplicate, nothing written;
3. canonical URL — refresh the existing document in place;
4. otherwise insert a new document.

Response: `201` when storage created a document, `200` when it did not (a
duplicate, an in-place refresh, or an idempotent replay). Errors are
`{"error": "...", "message": "..."}`.

```sh
curl -X POST http://127.0.0.1:8799/capture \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"title":"Brushless commutation","url":"https://example.org/bldc",
       "source_type":"web","body":"three hall sensors, six steps, back-EMF…"}'

curl -H "authorization: Bearer $MEM2_TOKEN" \
  'http://127.0.0.1:8799/search?q=how+does+the+controller+switch+windings'
```

The server never fetches `url`; it is provenance only. Extraction happens in
the collector, before the request.

## Search

`GET /search` and `POST /search` run the same three modes:

- `text` — FTS5 with the `trigram` tokenizer, so the query is a substring
  search;
- `semantic` — vector search over `bge-m3` embeddings;
- `hybrid` (default) — reciprocal rank fusion of both, one result per document.

If the embedding endpoint is unavailable, semantic search answers `503`, while
hybrid falls back to full text with `degraded: true` and an explanatory note.

## Discover and decisions

`POST /discover` proxies one web search through the configured OpenAI-compatible
endpoint and returns the results without storing them. A result becomes a
memory only when a client explicitly captures it.

`POST /decide` is the optional second stage of automatic capture. It receives a
candidate's URL (without query string or fragment), title, source type and
readability numbers — never page text — and answers one closed label:
`keep`, `skip` or `unsure`. Only an explicit `skip` stops a capture.

The full request path and internal invariants are in
[`architecture.md`](architecture.md).
