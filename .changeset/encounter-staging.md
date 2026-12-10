---
default: minor
---

# Encounter review and consolidation

Capture now records an **encounter** rather than assuming every page is worth
archiving forever. A document keeps its full body and is due for review
immediately; on the next pass, a consolidation worker asks the user's retention
policy whether to keep it. A document is never reduced without a summary, and
never moved to a tier that would leave it with no searchable surface; if either
is missing the worker retries later.

The policy is a small graph stored per user and edited on a new **Retention**
page. Nodes branch on the captured domain, URL path, source type, readability
numbers reported at capture, encounter count, or age since the first or last
capture, or ask the decision model one closed question
(`keep`, `demote`, `unsure`). A `settle` terminal settles at `semantic`
(keeping gist, chunks and vectors) or at `stub` (discarding chunks and
vectors too); a `defer` keeps the text for another review after a set
number of days. There is no separate keep terminal — a long `defer` holds
text at `full`. A model node
chooses what the model may see: metadata only, metadata plus the gist, or
metadata, gist and a capped excerpt. The built-in default holds verbatim
captures with a long defer and otherwise runs
`entry → age(last capture, 7 days) → demote`, with `else → defer(7 days)` and no
model calls: age is the only retention gate, so there is no separate holding
period for the server and the graph to disagree about. A row reviewed early
keeps its text. A model failure or unavailable model keeps the text without
following the `unsure` edge; only a genuine `unsure` answer follows it, and
an unwired `unsure` keeps the text. Reset returns to the default; the graph
is available at `GET`/`PUT`/`DELETE /consolidation`.

Re-encounters are counted: `seen_count` and `last_seen_at` are updated by a
duplicate capture or an in-place refresh, and every capture marks the row due
again, so a page still in use is not downscaled mid-use. The count is not the
default retention signal — the graph ignores it unless a `visits` node opts in —
and there is no client-reported attention API.

Consolidation is on by default and can be tuned with `MEM2_CONSOLIDATION`,
`MEM2_CONSOLIDATE_INTERVAL_SECS` and `MEM2_CONSOLIDATE_RETRY_SECS`.

The extension groups repeated visits to the same page into one encounter bucket:
visits closer together than **New encounter after** capture once, and every visit
inside the bucket refreshes it so an open or frequently reloaded page stays in
the same encounter.

This release removes the features that competed with that model: tagging and the
per-user taxonomy, the previous automatic age-based retention rules, the
`archived` tier and its manual tier-change route. The ladder is now
`full -> semantic -> stub`, moved only by consolidation; deletion remains the
explicit control. `MEM2_TAGGING`, `MEM2_TAG_*`, `MEM2_TOPICS` and
`MEM2_RETENTION_INTERVAL_SECS` are gone.

Schema v10 adds `document.seen_count`, `document.last_seen_at` and
`document.consolidate_after` (and the `document_event` table). Existing
documents start with `seen_count = 1`, `last_seen_at = captured_at` and no
pending review, so no existing memory is consolidated until it is captured
again. Schema v11 restores former `archived` rows to `full` and drops the tag
and retention tables and columns. Schema v12 removes the unused
`document_event` table, v13 adds `consolidation_policy`, and v14 stores
the capture-time readability numbers (`quality_root`, `quality_chars`,
`quality_link_density`, `quality_paragraphs`) that extension captures now send
with each page; captures without them read as not readable in the graph.
Schema v15 gives every user a stored `consolidation_policy` row seeded with
the default graph (resetting writes the default back instead of deleting the
row), so the API no longer needs a `custom` flag to say where a graph came from.
