---
default: minor
---

# Document summaries and a generic job queue

Every document can now carry a short generated preview, written by a second
background stage on the `document_job` queue. The summary is stored on the
document and survives every storage tier, so a memory whose text has been
discarded still has something readable to show. Search returns it as its own
`summary` field next to `snippet`, and the web UI falls back to it when a hit has
no text excerpt left; the archive list uses it as the card preview.

The summary worker needs `OPENAI_API_KEY` like tagging and calls the proxy's
OpenAI-compatible `/chat/completions` endpoint. It is on by default and can be
turned off with `MEM2_SUMMARY=0`; `MEM2_SUMMARY_MAX_CHARS`,
`MEM2_SUMMARY_TIMEOUT_SECS` and `MEM2_SUMMARY_MODEL` tune the call. Schema
migration 9 adds `document.summary` and queues the stage for documents that still
have text, skipping verbatim and text-less tiers.

Summaries are previews, not an index: they are never written to full-text search
or embedded.
