---
default: patch
---

# GUI watch-history captures now fetch captions when yt-dlp is configured

Dropping a YouTube Takeout `watch-history.json` on the desktop app's Capture page (or through `CollectorService::capture_once`) now fetches each video's published subtitles whenever a `fetch_subtitles` tool is configured in the collector settings, instead of always importing title/channel/watch-time metadata only. Without the tool the behavior is unchanged (metadata only, no network calls), and previously captured metadata-only entries under the `capture` source are re-captured with captions because the subtitle-fetch flag feeds their state fingerprint. The Capture page's YouTube Takeout card now says captions are included when the subtitles tool (yt-dlp) is configured.
