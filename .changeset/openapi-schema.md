---
default: minor
---

# OpenAPI schema, and the retention node as a tagged union

`GET /openapi.json` now serves an OpenAPI 3 document generated from the
router and its DTOs (committed as `server/openapi.json`, with a test that
fails when the two drift; regenerate with
`cargo run -q -p mem2 --bin openapi > server/openapi.json`). It covers every
route with request/response shapes, the uniform error body, and the three
auth modes plus the session CSRF header as security schemes. The web UI's
and the browser extension's clients are generated from it with Hey API
(`pnpm --filter mem2-web run generate:api`,
`pnpm --filter mem2-extension run generate:api`), replacing the
hand-maintained wire mirrors and raw `fetch` call sites. Each client keeps
its own transport semantics (session CSRF injection and one rotated-token
retry in the web UI; per-settings server URL and bearer key, and
degrade-on-failure, in the extension).

The retention graph's `Node` is remodelled from one flat struct into a
tagged union on `kind`: each variant (in Rust and in the editor's
`PolicyNode`) carries only the fields its condition reads, which is also how
the OpenAPI schema and a retried save now serialise it. Stored graphs in the
former flat format still parse — undeclared fields are ignored — and are
rewritten in the tagged form on the next save; `version` stays 1.

Two wire tightenings ride along: `POST /documents` now rejects an unknown
`processing` value at parse time (still a 400) instead of after validation,
and `/decide`'s `decision` is a closed `keep|skip|unsure` enum in the schema
(the JSON values are unchanged).
