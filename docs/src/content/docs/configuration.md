---
title: Configuration
description: "Every environment variable, its default and how mem2 reads it."
---

mem2 reads `.env` from the working directory (keep it mode `600`) and
the process environment. `MEM2_AUTH_MODE` selects which authentication settings
are required; every other variable has a default. The commented template is `.env.example` in the repository root.

Under NixOS the same variables come from `Environment=` plus an
`EnvironmentFile=`; there is no need for a `.env` file.

## Authentication

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_AUTH_MODE` | `static` | `static`, `oidc` or `forward-auth`. |
| `MEM2_TOKEN` | — | Static mode only. Required there; generate one with `openssl rand -hex 16`. |
| `MEM2_OIDC_ISSUER` | — | OIDC only. Absolute issuer URL, compared exactly with the token's `iss`. |
| `MEM2_OIDC_AUDIENCE` | — | OIDC only. Expected `aud` claim. |
| `MEM2_OIDC_CLIENT_ID` | — | OIDC only. Browser client id used by the SPA login. |
| `MEM2_TRUSTED_PROXIES` | — | Forward-auth only. Comma-separated exact proxy IPs, e.g. `127.0.0.1,::1`. |
| `MEM2_SESSION_IDLE_SECS` | `43200` | Browser session idle timeout (12 hours). Must not exceed the absolute lifetime. |
| `MEM2_SESSION_MAX_SECS` | `2592000` | Absolute browser session lifetime (30 days). |

`static` keeps the original bearer-token behaviour. `oidc` fetches the issuer's
`/.well-known/openid-configuration` and JWKS, then verifies `iss`, `aud` and
`exp`; keys are cached for an hour and refreshed once when an unknown `kid`
appears. `forward-auth` reads Authelia's `Remote-User` header, but only from the
socket peer addresses in `MEM2_TRUSTED_PROXIES` — `X-Forwarded-For` is not
trusted. `/health` reports the active mode in `auth_mode`.

The web UI signs in through `POST /api/session` and then uses an opaque
server-side session cookie; API keys stay client credentials and cannot
create a session. Sessions expire after `MEM2_SESSION_IDLE_SECS` without a
request or `MEM2_SESSION_MAX_SECS` after creation, whichever comes first. In
`static` mode the session is also tied to `MEM2_TOKEN`, so rotating the token
signs every browser out. See [API](/api/) for the CSRF header contract.

## Core

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_ADDR` | `127.0.0.1:8799` | `HOST:PORT`. Keep it on loopback and reverse-proxy with TLS for remote access. |
| `MEM2_TITLE` | `mem2` | Instance name in the web app header and browser tab. Up to 48 characters. |
| `MEM2_DB_BACKEND` | `sqlite` | `sqlite` or `postgres`. |
| `MEM2_DB` | `data/mem2.db` | SQLite only. One file; its parent directory must exist. |
| `MEM2_DATABASE_URL` | — | Postgres only. Required when the backend is `postgres`; never logged in full. |
| `OPENAI_API_KEY` | — | Enables embeddings, discovery, summaries and capture decisions. |
| `OPENAI_BASE_URL` | `https://api.openai.com/v1` | Any OpenAI-compatible server. |

Without `OPENAI_API_KEY`, capture and full-text search still work. Semantic
search, `/discover`, summaries and model-backed capture decisions stay off.

## Database backend

`sqlite` is the default and the smallest deployment: one file, no server. It
uses FTS5 with a trigram tokenizer for text and `sqlite-vec` for vectors.

`postgres` keeps the same API, queues and search results but stores them in a
server. It needs a database where `pgvector` and `pg_trgm` can be created; the
binary runs `CREATE EXTENSION IF NOT EXISTS vector, pg_trgm` during its own
versioned migrations, so the connecting role must be allowed to do that. Text
search uses GIN indexes (`tsvector` ranking for words, `pg_trgm` for
half-remembered substrings) and vectors are `halfvec` with an HNSW cosine index.

Both backends create their schema and apply migrations on startup. An archive
belongs to the backend that wrote it; there is no cross-backend copy or import
command, so choose the backend before capturing.

`/health` reports the active backend in `db_backend`.

## Embeddings and search

| Variable | Default | Notes |
| --- | --- | --- |
| `EMBED_MODEL` | `bge-m3` | Pinned in the database. |
| `EMBED_DIM` | `1024` | Pinned in the database. |
| `MEM2_EMBED_BATCH` | `32` | Chunks per embeddings request, 1–256. |
| `MEM2_CHUNK_TARGET` | `3500` | Characters per chunk, 256–8192. |
| `MEM2_CHUNK_OVERLAP` | `300` | Must stay below half of the chunk target. |
| `MEM2_MAX_BODY_BYTES` | `1048576` | Also the HTTP body cap, 1024–8 000 000. |
| `MEM2_MAX_QUERY_CHARS` | `2000` | At least 8. |
| `MEM2_REQUEST_TIMEOUT_SECS` | `25` | Whole-request wall clock. |
| `MEM2_SEARCH_TIMEOUT_SECS` | `10` | The query-embedding call only. |
| `MEM2_DISCOVER_TIMEOUT_SECS` | `20` | The web-search call behind `/discover`. |

The model name and vector width are recorded in the database. A later start with
a different `EMBED_MODEL` or `EMBED_DIM` is refused, because stored similarity
scores would no longer mean anything. Re-embedding means a fresh `MEM2_DB`.

## Capture decisions

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_DECISIONS_MODEL` | unset | Optional model id for `/decisions`; unset uses the proxy default. |
| `MEM2_CAPTURE_DECISIONS` | `ambiguous` | `off`, `ambiguous` or `all`; how much `/decide` may ask the model. |
| `MEM2_DECIDE_TIMEOUT_SECS` | `8` | Capture-decision budget; a timeout falls back to local gates. |

Capture decisions see only the URL path, title, source type and readability
numbers, never page text.

## Summaries

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_SUMMARY` | `1` | `0` leaves documents without a generated preview. |
| `MEM2_SUMMARY_MAX_CHARS` | `6000` | Body characters sent to the chat endpoint, 500–50 000. |
| `MEM2_SUMMARY_TIMEOUT_SECS` | `20` | One summary call. |
| `MEM2_SUMMARY_MODEL` | unset | Optional model id for `/chat/completions`; unset uses the proxy default. |

The summary worker needs `OPENAI_API_KEY` and writes one or two
plain sentences per document. It runs while the body is still at the `full` tier
and stores the result on `document.summary`, where it survives every later tier
move; search returns it as a display fallback when no text excerpt is left.

## Categorization

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_CATEGORIZE` | `1` | `0` leaves documents uncategorized (a `category` retention node then only ever sees its `else` edge). |
| `MEM2_CATEGORIZE_MAX_CHARS` | `6000` | Body characters sent to the decisions endpoint, 500–50 000. |
| `MEM2_CATEGORIZE_TIMEOUT_SECS` | `20` | One categorization call. |

The categorization worker needs `OPENAI_API_KEY` and asks the decisions proxy
three fixed closed questions per prose document — `topic` (technology,
science, health, money, culture, other), `durability` (evergreen, ephemeral)
and `language` — storing the chosen labels on the document, where they
survive every tier move. A `category` node on the Retention page branches on
them deterministically, and `/search` and `/documents` accept a repeatable
`category=kind:label` filter; hits and documents return the labels as
`categories`. The vocabulary is fixed in the binary: there is no per-user
taxonomy to edit, and without a key the jobs stay pending and documents are
simply uncategorized.

## Encounter consolidation

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_CONSOLIDATION` | `1` | `0` disables automatic consolidation; documents then stay at `full`. |
| `MEM2_CONSOLIDATE_INTERVAL_SECS` | `3600` | How often the worker reviews documents that are due. |
| `MEM2_CONSOLIDATE_RETRY_SECS` | `86400` | How long a retry waits when a summary or embeddings are still missing. |

The decision comes from the caller's retention graph, edited on the **Retention**
page. A capture is due for review as soon as it is stored; the built-in default
runs `entry → age(last capture, 7 days) → settle (semantic)` (verbatim captures
settle as-is at `full` without running the graph), with `defer(7 days)` on the
`else` branch: at seven days the row moves to `semantic` (the source, title, gist,
chunks and vectors stay; the body does not), while an earlier review keeps the
text and checks again later. A domain, source type, category, visit count, age or model
review can hold a source at `full` with a long `defer`, and no model is called
unless the graph contains a `model` node. A branch can instead end at a
**Remove document** node, which deletes matched documents entirely and
permanently — no gist or vectors required — while chunkless verbatim captures
never reach the graph and so are never removed by it. A document with no summary or
incomplete embeddings is retried rather than reduced, and every capture makes the
row due again. There is no separate holding-period setting: the `age` node is the
gate, and a `defer` node sets each later review.

## Logging and origins

| Variable | Default | Notes |
| --- | --- | --- |
| `RUST_LOG` | `info,mem2=info,tower_http=info,reqwest=warn` | `tracing-subscriber` filter syntax. |
| `MEM2_CORS_ORIGINS` | unset | Comma-separated exact origins, no wildcards, e.g. `https://mem.example`. Empty means same-origin only. Entries must be bare `http(s)` origins; the API then answers credentialed CORS for them. |

Secrets are never logged: `Config`'s `Debug` prints only their lengths.
