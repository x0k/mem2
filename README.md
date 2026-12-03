# mem2

Personal memory search: capture text from wherever you read it, then find it later
by substring, by meaning, or both. One Rust binary, one SQLite file, no Postgres,
no crawler, no daemon.

- **Text** — SQLite FTS5 with the `trigram` tokenizer, so queries are substrings:
  what a half-remembered sentence actually needs.
- **Semantic** — `bge-m3` vectors (1024 dims) in `sqlite-vec`.
- **Hybrid** — reciprocal rank fusion of both, one result per document.
- **Extra** — `/discover` proxies one web search and stores nothing; a background
  worker tags documents by topic, durability and language.

The server **never fetches a source URL**. The browser extension, a CLI or a
script extracts the page at the edge and POSTs the text; the URL is stored for
provenance. Capture is always an explicit action.

## Quick start

```sh
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN and OPENAI_API_KEY
./result/bin/mem2           # UI and API on http://127.0.0.1:8799
```

Without `OPENAI_API_KEY`, capture and full-text search still work; semantic
search and tagging stay off.

```sh
curl -X POST http://127.0.0.1:8799/capture \
  -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
  -d '{"title":"Brushless commutation","url":"https://example.org/bldc",
       "source_type":"web","body":"three hall sensors, six steps, back-EMF…"}'

curl -H "authorization: Bearer $MEM2_TOKEN" \
  'http://127.0.0.1:8799/search?q=how+does+the+controller+switch+windings'
```

The bundled UI at `/` has capture, search, filters, tags and Discover.

## Browser collector

`extension/` is a Manifest V3 extension for Chrome, Edge, Brave and other
Chromium browsers. Load it unpacked, enter the server URL and `MEM2_TOKEN` in its
settings, and pages are captured automatically as you read.

Filters decide what qualifies: an allowlist or blocklist of hosts/URL globs, a
minimum text length, and a recapture window. The toolbar popup previews the page,
shows whether it qualifies, and has manual **Capture now** / **Save selection**
overrides. The right-click menu and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
also capture immediately.

- **Save page** sends the readable text and URL, so re-capturing refreshes the
  same document.
- **Save selection** sends the selected text as a note without a URL, so it
  cannot overwrite the full page.

See [`extension/README.md`](extension/README.md) for install and filter details.

## API

Every route except `/health`, `/` and `/app.js` takes
`Authorization: Bearer <MEM2_TOKEN>`.

| Route | Purpose |
| --- | --- |
| `POST /capture` | Store text. `201` created, `200` updated or duplicate. Supports `Idempotency-Key`. |
| `GET /search`, `POST /search` | `q`, `mode=text\|semantic\|hybrid`, `limit`, `offset`, `source_type`, `domain`, `since`, `until`, `tag`. |
| `POST /discover` | `{"query": …, "max_results": 5}` → web results, stored nowhere. |
| `GET /tags` | Tag labels and document counts. |
| `GET /documents` | List newest first. |
| `GET /documents/{id}` | One document, with body and tags. |
| `DELETE /documents/{id}` | Remove it from documents, chunks, vectors, FTS and tags. |
| `POST /admin/requeue` | Requeue chunks that are not pending. |

Capture accepts `body`, `title`, `url`, `domain`, `source_type`
(`note|web|video|document|other`) and `idempotency_key`. Dedupe runs in this
order: idempotency key, content hash, canonical URL (refresh in place). Errors are
`{"error": "...", "message": "..."}`.

## Configuration

`.env` (mode 600) or any environment. `MEM2_TOKEN` is the only required
variable. The full set is documented in [`.env.example`](.env.example).

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_TOKEN` | — | Required bearer token. |
| `MEM2_ADDR` | `127.0.0.1:8799` | Keep it on loopback; reverse-proxy with TLS for remote access. |
| `MEM2_DB` | `data/mem2.db` | One file; its parent directory must exist. |
| `OPENAI_API_KEY` | — | Enables embeddings, discovery and tagging. |
| `OPENAI_BASE_URL` | `https://api.openai.com/v1` | Any OpenAI-compatible server. |
| `EMBED_MODEL` / `EMBED_DIM` | `bge-m3` / `1024` | Pinned in the database; a mismatch is a startup error. |
| `MEM2_TAGGING` | `1` | `0` disables the background tag worker. |
| `MEM2_TOPICS` | `technology,science,health,money,culture,other` | `label` or `label=description`, 2–12 entries. |

Secrets are never logged; `Config`'s `Debug` prints only their lengths.

## Development

```sh
nix develop path:.

mk dev      # cargo run on 127.0.0.1:8799
mk test     # unit tests, no network
mk check    # fmt + clippy + tests
mk e2e      # release build + scripts/e2e.sh (real endpoints when .env has a key)
mk bench    # offline 20 000-document benchmark
```

The `mkfile` is just a list of those cargo commands. If the checkout has no
commit yet, pass `path:` to Nix (`nix develop path:.`); once the files are
tracked, plain `nix develop` works too.

## More

- [`docs/architecture.md`](docs/architecture.md) — schema, request paths, workers,
  design decisions.
- [`docs/benchmark.md`](docs/benchmark.md) — measured footprint and latency.
- [`nix/module.nix`](nix/module.nix) — `services.mem2` NixOS module.
