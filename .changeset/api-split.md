---
default: major
---

# Breaking API split: public `/api/v1/*`, first-party `/api/internal/*`

The flat root route space is gone. The public API now lives under `/api/v1/` (`/api/v1/documents`, `/api/v1/search`, `/api/v1/decide`, `/api/v1/categories`, `/api/v1/me`, and the schema at `/api/v1/openapi.json`), with unchanged explicit-identity semantics: idempotency key, then `external_id`, then body hash — `url` is provenance only there. `/health` stays at the root; it is an ops probe, not API.

Routes only first-party clients call moved to `/api/internal/`: session bootstrap, API-key management, the whole consolidation feature (read included), web-search discovery, and a deriving create route. They stay documented in the same OpenAPI document so first-party clients can generate from one spec, but they carry no version segment of their own — the spec notes they are versioned together with the version in `info.version`, ship in lockstep with the bundled clients, and are not a public contract. Page identity is derived from the shared `urlcanon` crate wherever the client runs: the extension via WASM, the desktop GUI in its Tauri Rust proxy, and Android via a new JNI `liburlcanon.so` — those three post the canonical URL as an explicit `external_id` to the public API. The web app is the one exception: it posts no key to `POST /api/internal/documents`, where the server handler canonicalises and derives `external_id` for prose captures (explicit keys still win, verbatim still requires an explicit key, and uncanonicalisable or over-long URLs fall back to body-hash identity), so the SPA ships no canonicaliser of its own. The collector daemon stays on the public API with its explicit IDs. The unused `POST /admin/requeue` route was removed outright (the store-level requeue primitive remains for tests).

**Upgrade the server and every client together.** There is no compatibility window: old collector, Android, extension and GUI binaries talking to a new server (or a new client talking to an old server) get JSON 404s from the retired root routes.
