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
provenance. Capture happens at the edge, either automatically while you browse or
as an explicit action.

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

Filters decide what qualifies: an allowlist or blocklist of URLPatterns, optional
site registries you upload yourself (for example an English or Russian list —
none are bundled; starter files live in [`registries/`](registries/)), a
readability gate, and a recapture window. Borderline
pages can be sent to the server's decision model; it sees the URL (without its
query string), title and readability numbers, never the page text. If the model
is unavailable, the local gates win. The toolbar popup previews the page, shows
whether and why it qualifies, and has manual **Capture now** / **Save selection**
/ **Highlight page** overrides plus **Always allow** / **Never capture** rules for
the current site. The right-click menu and
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> also capture immediately;
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd> saves the selection.

- **Save page** sends the readable text and URL, so re-capturing refreshes the
  same document.
- **Save selection** sends the selected text as a note without a URL, so it
  cannot overwrite the full page; the source URL goes in the body.
- **Highlights** — mark several passages on a page and save them together as one
  note with the source URL.
- **Outbox** — a capture that cannot reach the server is retried from a durable
  queue with the same idempotency key, so a sleeping laptop or a restart does
  not lose pages.
- **Backup** — settings and site registries can be exported and imported without
  the token.
- **YouTube videos** are stored as `source_type: "video"` with the title,
  channel, description, duration and timestamped transcript. Home, search and
  channel pages are skipped automatically; opening a video captures it.

See [`extension/README.md`](extension/README.md) for install and filter details.

## API

Every route except `/health`, `/` and `/app.js` takes
`Authorization: Bearer <MEM2_TOKEN>`.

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
| `MEM2_CAPTURE_DECISIONS` | `ambiguous` | `off`, `ambiguous` or `all`; how much `/decide` may ask the model. |
| `MEM2_DECIDE_TIMEOUT_SECS` | `8` | Capture-decision budget; a timeout falls back to the local gates. |
| `MEM2_TOPICS` | `technology,science,health,money,culture,other` | `label` or `label=description`, 2–12 entries. |

Secrets are never logged; `Config`'s `Debug` prints only their lengths.

## Docker

The image is a two-stage build: Rust compiles a release binary, and the runtime
is [`distroless/cc-debian12`](https://github.com/GoogleContainerTools/distroless)
— glibc, libgcc and CA certificates, but no shell, package manager or `curl`. It
runs as uid/gid `10001` and is about 31 MB.

```sh
docker build -t mem2 .

docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  -v mem2-data:/data \
  --env-file .env \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB=/data/mem2.db \
  mem2
```

The image already sets `MEM2_ADDR=0.0.0.0:8799` and `MEM2_DB=/data/mem2.db`, but
`.env` from the repository sets both to host values, so the two `-e` flags above
override them. Drop those lines from your env file instead if you prefer. The
database lives in the `/data` volume; with a bind mount, make the directory
writable by uid `10001` (`chown 10001:10001 ./data`).

`MEM2_TOKEN` is required and is read from the environment at run time, never
baked into the image. Publish the port on loopback and put TLS in front, exactly
as for a native install. `docker inspect --format '{{.State.Health.Status}}' mem2`
reports the `/health` check, which runs `mem2 --healthcheck` inside the container.
The distroless runtime has no shell, so `docker exec mem2 sh` does not work; use
`docker logs mem2`, the API or `docker inspect` instead.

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
