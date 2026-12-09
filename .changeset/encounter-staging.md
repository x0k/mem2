---
default: minor
---

# Encounter staging and consolidation

Capture now records an **encounter** rather than assuming every page is worth
archiving forever. A document keeps its full body for a staging window
(`MEM2_STAGING_SECS`, seven days). When that window expires, a consolidation
worker decides how much of it to keep: a source that was captured again keeps its
text; a one-off capture becomes a pointer with its title, URL, summary, chunks
and vectors intact. A document is never reduced without a summary, and never
moved to a tier that would leave it with no searchable surface; if either is
missing the worker defers and retries.

Re-encounters are counted: `seen_count` and `last_seen_at` are updated by a
duplicate capture or an in-place refresh, and every capture re-opens the staging
window so a page still in use is not downscaled mid-use. Consolidation therefore
uses one signal the server can observe for itself; there is no client-reported
attention API.

Consolidation is on by default and can be tuned with `MEM2_CONSOLIDATION`,
`MEM2_CONSOLIDATE_INTERVAL_SECS` and `MEM2_CONSOLIDATE_RETRY_SECS`. An
unengaged document settles at `semantic`, the natural pointer tier, and is never
reduced without a gist.

The extension groups repeated visits to the same page into one encounter bucket:
visits closer together than **New encounter after** capture once, and every visit
inside the bucket refreshes it so an open or frequently reloaded page stays in
the same encounter.

This release removes the features that competed with that model: tagging and the
per-user taxonomy, age-based retention rules, the `archived` tier and its manual
tier-change route. The ladder is now `full -> semantic -> stub`, moved only by
consolidation; deletion remains the explicit control. `MEM2_TAGGING`,
`MEM2_TAG_*`, `MEM2_TOPICS` and `MEM2_RETENTION_INTERVAL_SECS` are gone.

Schema v11 adds `document.seen_count`, `document.last_seen_at` and
`document.consolidate_after`. Existing documents start with `seen_count = 1`,
`last_seen_at = captured_at` and no staging window, so no existing memory is
consolidated until it is captured again. Former `archived` rows are restored to
`full`; tag and retention tables and columns are dropped. Schema v12 removes the
unused `document_event` table.
