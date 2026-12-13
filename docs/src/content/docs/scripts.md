---
title: Using mem2 from scripts
description: Save and search memories from the command line or your own tools.
---

Anything that can send JSON can capture to mem2. You only need an API key
(see [Settings](/settings/)) and your server's address.

## Save a memory

```sh
curl -X POST http://127.0.0.1:8799/api/v1/documents \
  -H "authorization: Bearer $MEM2_API_KEY" \
  -H 'content-type: application/json' \
  -d '{"title":"Brushless commutation",
       "url":"https://example.org/bldc",
       "external_id":"https://example.org/bldc",
       "source_type":"web",
       "body":"three hall sensors, six steps, back-EMF…"}'
```

Send the same `external_id` again to update that memory in place — for
example, when re-saving a page that changed. Without an `external_id`,
sending identical text twice saves it once. The `url` field is just a note
about where the text came from; mem2 never fetches it.

## Search

```sh
curl -H "authorization: Bearer $MEM2_API_KEY" \
  'http://127.0.0.1:8799/api/v1/search?q=how+does+the+controller+switch+windings'
```

The default search combines exact words and meaning. Add `&mode=text` or
`&mode=semantic` to choose one, and filter with `source_type`, `domain`,
`since`/`until`, or `category` if needed.

## The full reference

Your own mem2 serves a complete, always-up-to-date API reference at
`/api/v1/openapi.json` (for example, `http://127.0.0.1:8799/api/v1/openapi.json`).
It also documents the first-party `/api/internal/*` routes, versioned together
with v1 — those are for mem2's own apps, not a public contract, so build on
`/api/v1/*` only. If you
are building a client, start there rather than from these pages — it is
generated from the running server, so it cannot drift from what your
instance actually does.
