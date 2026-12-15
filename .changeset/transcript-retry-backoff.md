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

Long runs also checkpoint collector state every 25 entries, so
killing or upgrading mid-import loses at most one checkpoint window
instead of the whole run; the desktop GUI persists an in-flight
Capture import (paths + options) and resumes it automatically on
next launch, skipping checkpointed entries. The GUI capture task's
1-hour total timeout is gone (`timeoutMs: 0` disables it): a healthy
13k-entry Takeout import was previously aborted at exactly one hour;
explicit Cancel remains the stop path.
