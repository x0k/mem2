---
default: patch
---

# Smarter retries for missing YouTube transcripts

A Takeout/API import with subtitle fetching used to skip-and-retry every
entry whose transcript couldn't be obtained, on every poll, forever —
re-running `yt-dlp` and re-warning for videos that will never gain
captions in the requested languages (or that were removed).

Transcript failures are now classified. Definitive ones — no caption
track in the requested languages (yt-dlp succeeds with no track), or the
video reported unavailable/private/removed — are recorded for the
current fetch settings and not retried until those change (subtitle/
transcribe toggles, the error policy, and the `fetch_subtitles` command
are all in the state fingerprint). Transient ones (network errors,
HTTP 429, bot-wall challenges, generic yt-dlp exits) stay unrecorded
but back off across runs — 1m → 5m → 15m → 1h, stored in collector
state — instead of re-hammering the extractor on every poll. The
`on_transcript_error: fail`/`fallback` policy choice is unchanged;
only the retry behavior under `fail` gets smarter.
