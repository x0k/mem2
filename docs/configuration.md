# Configuration

mem2 reads `.env` from the working directory (keep it mode `600`) and
the process environment. `MEM2_AUTH_MODE` selects which authentication settings
are required; every other variable has a default. The commented template is
[`.env.example`](../.env.example).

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
server-side session cookie; API keys stay collector credentials and cannot
create a session. Sessions expire after `MEM2_SESSION_IDLE_SECS` without a
request or `MEM2_SESSION_MAX_SECS` after creation, whichever comes first. In
`static` mode the session is also tied to `MEM2_TOKEN`, so rotating the token
signs every browser out. See [`api.md`](api.md) for the CSRF header contract.

## Core

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_ADDR` | `127.0.0.1:8799` | `HOST:PORT`. Keep it on loopback and reverse-proxy with TLS for remote access. |
| `MEM2_DB_BACKEND` | `sqlite` | `sqlite` or `postgres`. |
| `MEM2_DB` | `data/mem2.db` | SQLite only. One file; its parent directory must exist. |
| `MEM2_DATABASE_URL` | — | Postgres only. Required when the backend is `postgres`; never logged in full. |
| `OPENAI_API_KEY` | — | Enables embeddings, discovery, tagging and capture decisions. |
| `OPENAI_BASE_URL` | `https://api.openai.com/v1` | Any OpenAI-compatible server. |

Without `OPENAI_API_KEY`, capture and full-text search still work. Semantic
search, `/discover`, tagging and model-backed capture decisions stay off.

## Database backend

`sqlite` is the default and the smallest deployment: one file, no server. It
uses FTS5 with a trigram tokenizer for text and `sqlite-vec` for vectors.

`postgres` keeps the same API, queues and search results but stores them in a
server. It needs a database where `pgvector` and `pg_trgm` can be created; the
binary runs `CREATE EXTENSION IF NOT EXISTS pgvector, pg_trgm` during its own
versioned migrations, so the connecting role must be allowed to do that. Text
search uses GIN indexes (`tsvector` ranking for words, `pg_trgm` for
half-remembered substrings) and vectors are `halfvec` with an HNSW cosine index.

Both backends migrate on startup. To move an existing archive once:

```sh
MEM2_DATABASE_URL=postgres://mem2:secret@127.0.0.1:5432/mem2 \
  mem2 migrate-db --from data/mem2.db
```

`migrate-db` refuses a target that already has documents unless `--force` is
passed, copies in one transaction, and verifies row counts and a SHA-256 digest
of every copied row before reporting success. Vectors are copied as the same
int8 values, not re-embedded. Point the service at Postgres only after the copy
succeeds, and keep the SQLite file as the rollback until you have checked
search and a fresh capture.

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

## Tagging and capture decisions

| Variable | Default | Notes |
| --- | --- | --- |
| `MEM2_TAGGING` | `1` | `0` leaves documents untagged. |
| `MEM2_TAG_MAX_CHARS` | `6000` | Body characters sent to the decisions endpoint, 500–50 000. |
| `MEM2_TAG_TIMEOUT_SECS` | `20` | One tagging call. |
| `MEM2_TOPICS` | `technology,science,health,money,culture,other` | `label` or `label=description`, 2–12 entries. |
| `MEM2_DECISIONS_MODEL` | unset | Optional model id for `/decisions`; unset uses the proxy default. |
| `MEM2_CAPTURE_DECISIONS` | `ambiguous` | `off`, `ambiguous` or `all`; how much `/decide` may ask the model. |
| `MEM2_DECIDE_TIMEOUT_SECS` | `8` | Capture-decision budget; a timeout falls back to local gates. |

Topic labels are lowercased and restricted to letters, digits, `-` and `_`
because they are used as `?tag=` filter values. Capture decisions see only the
URL path, title, source type and readability numbers, never page text.

## Logging and origins

| Variable | Default | Notes |
| --- | --- | --- |
| `RUST_LOG` | `info,mem2=info,tower_http=info,reqwest=warn` | `tracing-subscriber` filter syntax. |
| `MEM2_CORS_ORIGINS` | unset | Comma-separated exact origins, no wildcards. Empty means same-origin only. |

Secrets are never logged: `Config`'s `Debug` prints only their lengths.
