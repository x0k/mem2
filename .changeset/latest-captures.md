---
default: minor
---

# Show the newest captures by default

The home page now opens on a single **Latest** panel below Search: newest
captures first, with infinite scroll and the same card layout as search results.
Typing a query turns that panel into **Results**; clearing it brings the archive
back.

`GET /documents` now accepts the same `source_type`, `domain`, `since`, `until`
and `tag` filters as `/search`, so a filtered archive listing narrows the same
way a filtered search does. Both endpoints share one filter parser.
