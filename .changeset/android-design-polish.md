---
default: patch
---

# Android design polish: proper logo, bottom search bar, finished app bar

The Android client's launcher icon now uses the real brand letterforms — the bold monospace "m2" glyphs converted from a font to filled vector paths (matching the web favicon), sized inside the adaptive-icon safe zone, with a monochrome layer for themed icons. The in-app TopAppBar shows the brand mark and name on tab screens (the navigation bar already labels the current tab) and the document title with a proper back arrow when reading, replacing the in-content back button; the pre-Android-12 fallback theme now mirrors the shared web palette instead of an unrelated teal, and the window background has a dark variant so cold starts don't flash light. Search moved to a bottom-docked bar (Chrome-style) with leading/clear icons above which mode/source chips sit, and the bottom navigation bar is gone — Capture is a button beside the search field in the same row (with a pending-count badge), Settings moved to the top-app-bar action, and system back returns to Search from Capture/Settings; empty states gained an icon; category chips are honest non-clickable labels instead of tappable-looking no-ops; Dictate/Stop gained mic/stop icons; and the Capture tab icon was redrawn with rounded corners.
