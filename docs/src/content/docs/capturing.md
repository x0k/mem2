---
title: Capturing pages
description: Save pages, selections, highlights and video transcripts with the browser extension.
---

The **mem2 Capture** extension for Chromium browsers (Chrome, Edge, Brave,
Vivaldi — based on Chromium 148 or newer) and Firefox 128 or newer reads
pages in your browser and sends the text to your mem2. Your server never
fetches a page itself — if a page disappears later, your saved copy is
still there and still searchable.

## Install and connect

1. Download `mem2-extension-<version>.zip` (or `-firefox.zip` for Firefox)
   from the [GitHub Releases page](https://github.com/x0k/mem2/releases) and
   unzip it. (Building from a checkout works too:
   `pnpm --filter mem2-extension run build` produces both packages, in
   `extension/dist/` and `extension/dist-firefox/`.)
2. Chromium: open `chrome://extensions`, turn on **Developer mode**, choose
   **Load unpacked**, and select the unzipped folder. Firefox: open
   `about:debugging#/runtime/this-firefox`, choose **Load Temporary
   Add-on…**, and select the folder's `manifest.json` — a temporary add-on
   is removed when Firefox restarts, so load it again after a restart.
3. In mem2, go to **Settings → API keys** and create a key for the extension.
   Copy it — it is shown only once.
4. Open the extension's **Settings → Connection**, enter your server address
   (for example `http://127.0.0.1:8799`) and the key, save, and use
   **Test connection** to confirm everything works.

The key lives only in this browser profile. It can capture and search, but it
cannot manage other keys — creating and revoking keys always happens in the
web app.

## Automatic capture

Automatic capture is on by default once a key is set: pages are saved as you
visit them, but only pages that look worth keeping. The extension skips
things like login screens, home feeds, dashboards, and search-result pages,
and it ignores browser-internal pages and the mem2 app itself. Anything a
page does later cannot change what you saved.

Revisiting the same page within an hour counts as the same visit and is not
saved twice. Capturing a page again later refreshes the saved copy in place
if the page has changed, rather than creating a duplicate.

You can switch automatic capture off in the extension's settings. Manual
capture (below) always works regardless.

## Manual capture

Manual capture bypasses the automatic rules entirely:

- **Toolbar popup** — preview the page and choose **Capture now**,
  **Save selection**, or **Highlight page**.
- **Right-click** a page or a selection: **Save page to mem2** /
  **Save selection to mem2**.
- **Keyboard** — `Ctrl+Shift+M` (`⌘Shift+M` on macOS) captures the page;
  `Ctrl+Shift+U` saves the selection. You can change both shortcuts under
  `chrome://extensions/shortcuts`.

A selection is saved as a note with a link back to the page it came from;
saving the whole page keeps the page's text and address.

**Highlight page** puts a small toolbar on the page: select text to mark
passages, then **Save to mem2** stores them as one note. Marks live only in
the current page view — sending them is what saves them for good.

## Videos

On a YouTube video page, the extension saves the title, channel, description,
and a timestamped transcript made from the video's captions (your browser's
language first, manual captions preferred over automatic ones). Videos
without captions are still saved with their metadata; the popup tells you.
Different links to the same video (short links, embeds, Shorts) update one
saved memory instead of creating duplicates.

## Shaping what gets captured automatically

The popup's **Always allow this site** and **Never capture this site** buttons
set per-site rules with one click. For finer control, the extension's
**Settings → Capture** page has a small rule diagram you can edit visually —
for example, "wait a few seconds before reading the page", "allow this URL
pattern", or "only keep pages with real article text". You do not need to
touch it: the defaults are sensible, and manual capture always works.

You can also back up the extension's settings (without the API key) to a file
or to your mem2 server, and restore them in another browser profile from the
**Settings → Backup** tab.

## If the server is unreachable

Captures are queued in the browser and retried automatically when your server
comes back — nothing is lost because mem2 was restarting. The popup shows how
many captures are waiting. A queued capture is never sent twice.
