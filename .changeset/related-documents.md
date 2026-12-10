---
default: minor
---

# Related documents on the document page

`GET /documents/{id}/related` returns the caller's documents closest to the
given one by chunk embedding, closest first (`limit` default 5, max 20). The
queries are the document's own stored chunk vectors — no embedding-endpoint
call — grouped by document and scored by the closest chunk pair, kept only
within cosine distance 0.7. Long documents contribute at most 16 evenly
spaced chunk vectors as queries. A document with no embedded chunks
(`verbatim`, `stub`, or still waiting for the embedding worker) answers with
an empty list; a `semantic`-tier document still relates through its
surviving vectors.

The document page shows the result as a "Related memories" section using the
search result card, now extracted from `PagedList` as the shared
`MemoryCard` component (filter chips stay interactive only where callbacks
are passed; related cards show a similarity badge instead of the search
matched-kind pill).

Semantic-only search hits and related hits now carry the matching chunk's
full text as their snippet instead of a 320-character preview with a trailing
marker; display shortening is the client's job (`line-clamp` in the card,
whose snippet mapping also collapses paragraph whitespace so previews
cannot render a blank line and a lone ellipsis).

The stub-tier copy no longer claims a gist always remains: a document
settled to `stub` before its summary job ran has none, and the page now says
so. Tier pills are neutral-styled (no warn/err color encoding by variant),
and the source-type and tier pills carry uniform category icons.
