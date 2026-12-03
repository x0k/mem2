# mem2 collector

A small Manifest V3 extension for Chrome, Edge, Brave, Vivaldi and other
Chromium browsers. It reads pages in your browser and POSTs the extracted text to
`/capture`; the mem2 server never fetches the URL.

Pages are captured **automatically** when they finish loading. Filters decide
which pages qualify, and manual capture is always available.

## Install

1. Open `chrome://extensions` (or `edge://extensions`).
2. Enable **Developer mode**.
3. Choose **Load unpacked** and select this `extension/` directory.

There is no build step and no dependency.

## Configure

Open the extension's **Settings**, enter the mem2 base URL
(`http://127.0.0.1:8799` by default) and `MEM2_TOKEN`, then **Save**.

Use the URL you would open in a browser, for example `https://mem.example`.
Keep the token out of the URL. **Test connection** calls `/health` and shows the
schema version and document count.

Automatic capture needs access to every http(s) page, so that permission is
granted at install time. The token is stored with `chrome.storage.local` in this
browser profile; it is not synced and is only sent to the configured server.

## Automatic capture

The worker waits for the page to settle (`Wait before reading`), extracts the
readable text, and sends it only if it passes the filters. A page is skipped
when:

- automatic capture is off;
- the URL is not http(s), is a private/local address, or is the mem2 server
  itself;
- the host matches the **blocklist** (blocklist wins over the allowlist);
- the mode is **Only the allowlist** and the host matches nothing there;
- the page has fewer than **Minimum characters** of text;
- the same URL was already captured within the **Recapture after** window.

**Which pages?** offers two modes:

- **Everything except the blocklist** — good for a personal browser.
- **Only the allowlist** — quieter and more predictable.

Patterns are one per line, blank lines and `#` comments ignored:

- `example.com` — that host and its subdomains;
- `https://example.org/docs/*` — a URL glob;
- `*://*.example.net/*` — scheme and subdomain glob.

The defaults block the common webmail and account pages. Add your bank,
medical portals and anything else you would not want indexed.

## Use

- **Automatic** — navigate normally. The popup's **Last capture** line shows the
  most recent result.
- **Toolbar popup** — previews the page, says whether it qualifies for automatic
  capture, and has **Capture now** / **Save selection** overrides.
- **Context menu** — right-click a page or a selection and choose
  **Save page to mem2** / **Save selection to mem2**.
- **Keyboard** — <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
  (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) captures the page.
  Change it at `chrome://extensions/shortcuts`.

Manual capture bypasses the filters and flashes a green badge on success, red on
failure. Automatic capture is silent apart from the popup summary.

### Page vs. selection

**Save page** sends the readable text plus the page URL. Capturing the same URL
again refreshes that document in place, which is the intended behaviour for a
page that changed.

**Save selection** sends only the selected text, as a note without a URL. Sending
the page URL would trigger mem2's canonical-URL refresh and replace the full page
with the selection.

## What is extracted

The content script removes scripts, navigation, forms, sidebars and other
boilerplate, prefers `<main>` or the largest `<article>`, and collapses the
remaining block text. It keeps the page title (`og:title`/`<title>`) and URL.

Text is capped at 900,000 UTF-8 bytes so the JSON request fits mem2's default
1 MiB body limit. A longer page is truncated at a character boundary and the
result says so. `chrome://` pages, the extension's own pages and local files
cannot be scripted and are never captured.

## Files

| File | Purpose |
| --- | --- |
| `manifest.json` | MV3 manifest: host permissions, scripting, storage, context menus. |
| `settings.js` | defaults, pattern matching, filter decisions, seen/last storage. |
| `background.js` | extraction, automatic capture, capture requests, menus, shortcut. |
| `popup.html`, `popup.js` | preview, filter verdict, manual capture, last result. |
| `options.html`, `options.js` | connection, capture filters, health check. |
| `style.css` | shared dark UI. |
