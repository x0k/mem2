# mem2

A private, searchable second memory for the pages you read and the videos you
watch.

mem2 is one Rust process with one SQLite file by default (FTS5 + `sqlite-vec`;
an optional Postgres backend uses `pgvector` + `pg_trgm`). Capture is opt-in:
clients you install extract text at the edge and send it to `POST /documents`.
The server has no crawler, no headless browser and no screen recorder, so your
archive stays small and remains searchable after the original page changes.

## Quick start

```sh
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN and OPENAI_API_KEY
./result/bin/mem2           # UI and API on http://127.0.0.1:8799
```

Without `OPENAI_API_KEY`, capture and full-text search still work; semantic
search, summaries and discovery stay off.

Build the browser extension (**mem2 Capture**):

```sh
pnpm install
pnpm --filter mem2-extension run build
```

Open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**,
and select `extension/dist/`. Enter the server URL and an API key created under
**Settings → API keys**.

## Clients

- **Browser extension, mem2 Capture** (`extension/`) — a Manifest V3 extension
  for Chromium browsers. It captures pages, selections, highlights and YouTube
  transcripts, with URLPattern filters, optional site lists, a readability
  gate and a recapture window. See [`extension/README.md`](extension/README.md)
  for the filters and the popup overrides.
- **Scripts and other clients** — anything that can send JSON:

  ```sh
  curl -X POST http://127.0.0.1:8799/documents \
    -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
    -d '{"title":"Brushless commutation","url":"https://example.org/bldc",
         "external_id":"https://example.org/bldc",
         "source_type":"web","body":"three hall sensors, six steps, back-EMF…"}'
  ```

  `external_id` is the document's identity: send the same key to update a
  capture in place. Without it, an identical body is a duplicate by content hash.

  See [`docs/src/content/docs/api.md`](docs/src/content/docs/api.md) for the
  routes and capture semantics. The machine-readable contract is the
  generated OpenAPI 3 document served unauthenticated at
  `GET /openapi.json` (committed as `server/openapi.json`).

## How it works

```text
client (browser / script) ──► POST /documents ──► SQLite
                                                   ├─ documents
                                                   ├─ FTS5 trigram index
                                                   └─ bge-m3 vectors
                                                   ▲
                              background workers ──┘ (embeddings, summaries, consolidation)
GET /search ──► text | semantic | hybrid
```

The only outbound calls are to an OpenAI-compatible endpoint for embeddings,
summaries and capture decisions, plus the explicit `/discover` proxy. The bundled
SvelteKit UI serves search at `/`, capture at `/capture`, and discovery at
`/discover`; it is embedded in the binary.

## Documentation

Full documentation is in [`docs/`](docs) (Astro Starlight; preview with
`pnpm --filter mem2-docs run dev`). Start with
[architecture](docs/src/content/docs/architecture.md),
[configuration](docs/src/content/docs/configuration.md),
[API](docs/src/content/docs/api.md) or
[deployment](docs/src/content/docs/deployment.md).

## License

MIT. See [`LICENSE`](LICENSE).
