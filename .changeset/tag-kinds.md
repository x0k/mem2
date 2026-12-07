---
default: minor
---

# Editable tag kinds and variants

The Topics page now edits the whole tagging taxonomy instead of one label list.
Each kind has a slug, a title, instructions, a required flag and a closed set of
variants; users can add, remove and reorder kinds and variants. The tagging worker
asks one choice question per kind and stores only the configured variants.

The Tags page keeps the observed tags, so renaming or removing a label still
changes every document that carries it. `/topics` manages configuration and
`/labels` manages what is actually attached.

`GET /taxonomy` and `PUT /taxonomy` replace the old `/topics` endpoints. The
built-in seed is unchanged: the `topic` kind from `MEM2_TOPICS`, plus durability
and language. Existing databases migrate their topic list into the new tables
without relabelling documents.
