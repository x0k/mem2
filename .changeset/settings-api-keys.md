---
default: patch
---

# Move API keys into Settings

API keys now live on `/account` under **Settings → API keys**, next to the
session and instance panels. `/keys` redirects to `/account`, so bookmarks and
older browser-extension builds that open that URL keep working.
