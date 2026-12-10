---
default: minor
---

# Discover on the search page

Web discovery moves from its own `/discover` page onto the search page: the
separate route and navigation entry are gone, and the search box now drives
both lists. A three-state icon toggle (off / below / two columns, persisted
in `localStorage`, off by default) controls it — off runs no web search,
below lists web results after the memory cards, and two columns puts them
beside the cards once a query exists (before that the memory list keeps the
full width instead of sitting next to an empty column). Capturing a web
result refreshes the memory list so the new document appears immediately;
the `POST /discover` API itself is unchanged.

The search mode selector becomes a three-state icon toggle as well (blend /
type / sparkles for hybrid / text / semantic), and the whole search block is
laid out as labelled rows: the search field (caption, input, help text as
the placeholder), then one filters row with the toggles, the source/domain/
date fields and an icon-only clear button. There is no panel title and no
filters caption or divider.

`POST /search` (and `GET /search`) responses now carry
`counts: {text, semantic, both}` — `total` split by which leg(s) found each
hit, counted over the full answer set before paging. The results summary
shows the split when more than one kind is present (e.g. hybrid) instead of
the redundant mode name, and hit cards show similarity (`both · 87%`)
alongside the match kind during search.
