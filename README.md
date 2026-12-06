# mem2

A private, searchable second memory.

mem2 gives you a second memory for the pages you read and the videos you watch,
so you can find them again from a half-remembered phrase, a rough topic, or the
original source. Capture happens through collectors you install and configure,
not an always-on screen recorder: no desktop OCR, no crawler, and no separate
database service by default. Your archive is one SQLite file you own.

Under the hood it is one Rust process. SQLite with FTS5 + `sqlite-vec` is the
default; an optional Postgres backend (`pgvector` + `pg_trgm`) is available when
you already run a database server.

## Why

- **Memory without the screen recorder.** Everything is opt-in and
  configurable. Nothing is captured unless a collector you installed decides
  to send it.
- **Explicit, configurable collectors.** The browser collector applies your
  filters before a page is touched. Scripts and other clients use the same
  `POST /capture` API.
- **Search that matches memory.** Exact substrings for a half-remembered
  sentence, `bge-m3` embeddings for meaning, and reciprocal rank fusion when
  you want both.
- **Small and yours.** One binary, one file. It runs on a 1 vCPU / 1 GB box,
  and the archive is searchable even after the original page changes or
  disappears.

## Quick start

```sh
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN and OPENAI_API_KEY
./result/bin/mem2           # UI and API on http://127.0.0.1:8799
```

Without `OPENAI_API_KEY`, capture and full-text search still work; semantic
search, tagging and discovery stay off.

Then build and install the browser collector:

```sh
pnpm install
pnpm --filter mem2-extension run build
```

Open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**,
and select `extension/dist/`. Enter the server URL and an API key created under
**Keys** in its settings.

## Collectors

Collectors are the explicit part. The server never fetches a source URL; a
collector extracts the content where it lives and sends text, title and URL to
`/capture`.

- **Browser collector** (`extension/`) — a Manifest V3 extension for Chrome,
  Edge, Brave and other Chromium browsers. It captures pages as you read them,
  plus selections, highlights and YouTube transcripts. Filters decide what
  qualifies: allowlist/blocklist URLPatterns, optional site registries you
  upload, a readability gate, and a recapture window. Borderline pages can be
  sent to the server's decision model, which sees the URL (without its query
  string), title and readability numbers — never the page text. The popup
  previews the verdict and has manual **Capture now**, **Save selection** and
  **Highlight page** overrides. A durable outbox retries captures when the
  server is unreachable.
  See [`extension/README.md`](extension/README.md) for install and filter
  details.

- **Scripts and other clients** — anything that can send JSON is a collector.
  The API accepts text from a CLI, a scheduled job, a desktop tool, or a
  document importer:

  ```sh
  curl -X POST http://127.0.0.1:8799/capture \
    -H "authorization: Bearer $MEM2_TOKEN" -H 'content-type: application/json' \
    -d '{"title":"Brushless commutation","url":"https://example.org/bldc",
         "source_type":"web","body":"three hall sensors, six steps, back-EMF…"}'
  ```

  See [`docs/src/content/docs/api.md`](docs/src/content/docs/api.md) for routes
  and capture semantics.

## How it works

```text
collector (browser / script)
   │  extracts readable text at the edge
   ▼
POST /capture ──► SQLite
   │              ├─ documents
   │              ├─ FTS5 trigram index
   │              └─ bge-m3 vectors
   │
   ├─ background workers: embeddings and tags
   ▼
GET /search ────► text | semantic | hybrid
```

The server has no crawler and no headless browser. Its only outbound calls are
to an OpenAI-compatible endpoint for embeddings, tagging and capture decisions,
plus the explicitly requested `/discover` proxy. That keeps the service small,
and keeps the decision about what to remember at the edge, where you can see
and override it.

The bundled SvelteKit app at `/` has capture, search, filters, tags, Discover,
document detail, API-key management and OIDC PKCE sign-in. It is built into the
binary, so there is no separate asset directory to deploy.

## Documentation

The docs are an [Astro Starlight](https://starlight.astro.build/) site in
[`docs/`](docs). Run `pnpm --filter mem2-docs run dev` for a local preview.

- [`docs/src/content/docs/architecture.md`](docs/src/content/docs/architecture.md)
  — schema, request paths, workers, design decisions.
- [`docs/src/content/docs/configuration.md`](docs/src/content/docs/configuration.md)
  — every environment variable and its default.
- [`docs/src/content/docs/api.md`](docs/src/content/docs/api.md) — routes,
  capture fields and dedupe order.
- [`docs/src/content/docs/deployment.md`](docs/src/content/docs/deployment.md)
  — native binary, Docker, NixOS and reverse-proxy setup.
- [`docs/src/content/docs/releases.md`](docs/src/content/docs/releases.md)
  — versioning, release artifacts, the changelog and upgrade backups.
- [`docs/src/content/docs/development.md`](docs/src/content/docs/development.md)
  — build, test and benchmark commands.
- [`docs/src/content/docs/benchmark.md`](docs/src/content/docs/benchmark.md)
  — measured footprint and latency.
- [`extension/README.md`](extension/README.md) — browser collector install,
  filters, YouTube and outbox.
- [`nix/module.nix`](nix/module.nix) — the `services.mem2` NixOS module.

## License

MIT. See [`LICENSE`](LICENSE).
