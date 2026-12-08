---
default: minor
---

# Storage tiers and age-based retention

Memories can now be moved along a monotone storage ladder to save disk space as
they age. `full` keeps the original text, FTS row, chunk geometry and vectors;
`archived` gzips the body and drops the FTS row while keeping vectors;
`semantic` drops the body and keeps vectors; `stub` keeps only the document row,
tags and hashes.

`archived -> full` is reversible without re-embedding: the chunk boundaries are
preserved, so the server decompresses the body, refills the chunk text and
reinserts the FTS row. Later moves discard the text for good. A document may only
leave `full` once every chunk has a vector, so it cannot become invisible to both
search legs; a chunkless verbatim document cannot become `semantic`.

New API:

- `POST /documents/{id}/tier` with `{"tier":"full|archived|semantic|stub"}`;
- `GET`/`PUT /api/retention` for per-user age rules (`after_days`, `target_tier`,
  and the same filters as `/search`), session-only;
- `POST /api/retention/apply?dry_run=1|0` to run the rules on demand.

Filters now accept several tag labels: `tags` takes a string, a comma-separated
list or a JSON array, and `tag_mode=any|all` decides whether one or every label
must match. Search, `/documents` and retention rules all share the same
behaviour, and the web search panel and retention editor can select several
labels.

A background worker applies enabled rules every
`MEM2_RETENTION_INTERVAL_SECS` (default one hour). A new account starts with one
enabled policy for `ephemeral` documents: archived after 7 days, semantic after
365 and stub after 730. Clearing those rules is respected on later logins.
`GET /documents/{id}` now returns `storage_tier` and `body: null` once the text
is gone, and the web UI has a Retention page and a tier badge.

Schema v5 adds `document.storage_tier` and `document.body_z`; schema v6 adds
`retention_rule`. Existing documents migrate as `full` with no behaviour change.
