# Plan

Goal: multi-user mem2 with Authelia/OIDC login, per-user memory and API keys,
a SvelteKit SPA, a typed browser extension, and optional Postgres storage.

Work items are independent unless noted. Tick a box when done; no other edits needed.

## 1. Authentication: OIDC / Authelia

- [x] Replace the `MEM2_TOKEN` check in `src/auth.rs` with an `Authenticator` that returns `Principal { id, issuer, display_name }`.
- [x] Modes: `static` (current token, default), `oidc` (JWT via JWKS, `iss`/`aud`/`exp` checked), `forward-auth` (Authelia `Remote-User` header from trusted proxy IPs only).
- [x] Config: `MEM2_AUTH_MODE`, `MEM2_OIDC_ISSUER`, `MEM2_OIDC_AUDIENCE`, `MEM2_OIDC_CLIENT_ID`, `MEM2_TRUSTED_PROXIES`. Keep `MEM2_TOKEN` for static.
- [x] `/health` reports the auth mode; SPA and extension use it to pick a login UI.
- [x] Tests: expired/wrong-issuer/wrong-audience JWT rejected, spoofed forward-auth header rejected, static token still works.

## 2. Memory per user

- [x] Add `user` table and `document.user_id` with cascade delete; backfill existing rows to the default user in the migration.
- [x] Scope every lookup by user: hash/URL dedupe, idempotency, documents, search, tags, and the tag queue.
- [x] Prefilter vector KNN by user via a `user_id` metadata column; keep `?tag=` as a post-filter over user-scoped rows.
- [x] Add `api_key (id, user_id, name, key_hash, prefix, created_at, last_used_at, revoked_at)`; store SHA-256 + prefix only.
- [x] Tests: two users with the same URL/hash/tags stay isolated; cross-user id returns 404.

## 3. Abstract DB operations + Postgres

- [x] Add a `Store` trait for documents, chunks, tags, idempotency and the queues; `SqliteStore` wraps current `store.rs`, `PostgresStore` uses `sqlx`.
- [x] Add `TextIndex` (FTS5 vs `tsvector`/`pg_trgm`) and `VectorIndex` (`vec0` vs `pgvector` halfvec/HNSW) traits; both return the same hits, hybrid merge stays in `search.rs`.
- [x] Keep queue claims atomic on both backends (`FOR UPDATE SKIP LOCKED` on Postgres) and keep the `body_hash` guard in `finish_tags`.
- [x] Config: `MEM2_DB_BACKEND=sqlite|postgres`, `MEM2_DATABASE_URL`; versioned migrations for both; `mem2 migrate-db` one-time copy with count/hash verification.
- [x] Run the same conformance tests and `tests/e2e.rs` against both backends.

## 4. SvelteKit SPA: keys and tags

- [x] Replace `web/index.html` + `web/app.js` with a SvelteKit (static adapter) + TypeScript app in `web/dist/`, served by axum with an SPA fallback.
- [x] Routes: search, document detail, tags, keys, account; OIDC PKCE login callback.
- [x] Key endpoints: `GET/POST/DELETE /api/keys`; create returns the secret once; revoke takes effect immediately.
- [x] Tag endpoints: `GET /tags` with counts, rename, delete-label-from-all, optional per-document manual tags.
- [x] Change `finish_tags` to preserve `kind = 'user'` rows so manual tags survive a recapture.
- [x] `pnpm --filter mem2-web run format:check`, `pnpm --filter mem2-web run check`, `pnpm --filter mem2-web run lint`, and `pnpm --filter mem2-web run build` in CI; Docker build stage emits `dist/`.
- [x] Use a pnpm 12 workspace at the repository root (`package.json`, `pnpm-workspace.yaml`, one `pnpm-lock.yaml`); pin the version and use it in CI, Docker and Nix.

## 5. API key in the browser extension

- [x] Replace the `MEM2_TOKEN` setting with an API key; keep it in `chrome.storage.local`, excluded from export.
- [x] Send `Authorization: Bearer <key>` from background, decision, options and popup code.
- [x] On `401`/`403` show "key revoked — open mem2 → /keys" and stop outbox retries until the key changes; keep retries for `429`/`5xx`/timeouts.
- [ ] Optional: `chrome.identity.getAuthToken` against the same OIDC client as an SSO alternative.
- [x] Update `extension/README.md`; add an e2e case for capture with a generated and then revoked key.

## 6. Extension migration to TypeScript

- [x] Add the extension as a pnpm workspace package with Vite + TypeScript in `extension/src/` and a strict `tsconfig.json`; emit a single bundled MV3 service worker plus copied HTML/CSS/manifest into `extension/dist/`.
- [x] Migrate in order: shared types and messages → settings → queue → policy/decision/quality → adapters → background → popup/options.
- [x] Optional: Svelte for popup/options only; keep the service worker framework-free.
- [x] Add Vitest tests for policy matching, dedupe/backoff, decision URL stripping and the readability gate; cover the built `extension/dist/` in the e2e test.
- [x] `pnpm run typecheck && pnpm run build` in CI; behaviour (outbox, registries, YouTube, highlights, secret-free backups) unchanged.

### Capture pipeline editor

- [x] Store a per-browser DAG in `chrome.storage.local`; migrate the old `mode`/`allowlist`/`blocklist`/`minChars`/`decisions` fields into an equivalent default graph.
- [x] Execute the graph from one entry node with named filter outputs (`pass`/`fail`, `keep`/`skip`/`unsure`) and terminal capture/skip nodes; keep private/local/server guards outside the graph.
- [x] Add SvelteFlow to the options page only, with node configuration, validation and import checks; keep the MV3 worker framework-free and single-file.
- [x] Route automatic capture, popup previews and quick site rules through the pipeline; manual capture still bypasses it.
- [x] Add Vitest coverage for default migration, branching, decisions, page-dependent nodes and quick rules; update README.

## 7. CI setup

- [ ] Add a workflow running `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` and `cargo build --release` on push and PR.
- [x] Add frontend checks (`pnpm --filter mem2-web run check`, `pnpm --filter mem2-web run build`) and extension checks (`pnpm run typecheck`, `pnpm run build`, Vitest in `extension/`).
- [ ] Run `tests/e2e.rs` in CI against both SQLite and Postgres, with OIDC/forward-auth modes covered by integration tests.
- [ ] Build and smoke-test the Docker image; cache Cargo and pnpm dependencies between runs.

## 8. Releases

- [ ] Define a version scheme (semver) and keep the version in `Cargo.toml`, `extension/manifest.json` and the SPA in sync.
- [ ] Tag-triggered workflow: build release binaries for Linux (and any other supported target), publish a Docker image, and attach artifacts with checksums to a GitHub Release.
- [ ] Package the built extension (`extension/dist/`) as a zip for each release; document the load-unpacked path for development.
- [ ] Generate a changelog from merged PRs, mark breaking changes and config/env changes explicitly, and document the SQLite → Postgres and static-auth → OIDC upgrade paths.
- [ ] Publish release notes that state which backend/auth/tag migrations run at startup and how to back up before upgrading.
