---
default: minor
---

# Categorization job, category retention node, and category search filter

A background `categorize` job now labels prose documents with the three
fixed questions the decisions proxy can answer in one call: `topic`
(technology, science, health, money, culture, other), `durability`
(evergreen, ephemeral) and `language`. Labels live in the new
`document_category` table (schema v16, which also queues a job for every
existing prose document still at `full`), survive every storage tier, and
are replaced when a recapture refreshes the body. The vocabulary is owned
by the server — this deliberately does not restore the retired per-user
taxonomy, whose editable kinds forked labels per account and orphaned
stored rows whenever the taxonomy changed.

The labels feed two decisions. The Retention graph gains a `category` node
(`categoryKind` + `categoryLabels`, `match`/`else` like the domain and
source nodes), and a graph containing one waits while a document's
categorize job is still pending instead of branching on missing labels;
the labels also ride along in every model node's state. Search and
document listing gain a repeatable `?category=kind:label` filter (OR within
a kind, AND across kinds), and hits and documents return `categories` for display
as chips next to the source and domain.

Categorization is on by default when `OPENAI_API_KEY` is set, tunable with
`MEM2_CATEGORIZE`, `MEM2_CATEGORIZE_MAX_CHARS` and
`MEM2_CATEGORIZE_TIMEOUT_SECS`, and never blocks capture or search: without
a key documents stay uncategorized and a `category` node only ever sees its
`else` edge.
