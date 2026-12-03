# mem2 collector

A small Manifest V3 extension for Chrome, Edge, Brave, Vivaldi and other
Chromium browsers. It reads the page in your browser and POSTs the text to
`/capture`; the mem2 server never fetches the URL.

## Install

1. Open `chrome://extensions` (or `edge://extensions`).
2. Enable **Developer mode**.
3. Choose **Load unpacked** and select this `extension/` directory.

There is no build step and no dependency.

## Configure

Open the extension's **Settings**, enter the mem2 base URL
(`http://127.0.0.1:8799` by default) and `MEM2_TOKEN`, then **Save**.

Saving asks Chrome for access to that one origin. The token is stored with
`chrome.storage.local` in this browser profile; it is not synced and is only
sent to the configured server. **Test connection** calls `/health` and shows the
schema version and document count.

If mem2 is not on loopback, use the URL you would open in a browser, for example
`https://mem.example`. Keep the token out of the URL.

## Use

- **Toolbar popup** — previews the extracted text and has **Save page** /
  **Save selection**.
- **Context menu** — right-click a page or a selection and choose
  **Save page to mem2** / **Save selection to mem2**.
- **Keyboard** — <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
  (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) saves the page. Change it
  at `chrome://extensions/shortcuts`.

A successful save flashes a green badge and reports the chunk count; a failure
flashes red and shows the server's message in the popup or worker console.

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
remaining block text. It keeps the page title (`og:title`/`<title>`), URL and,
for pages with very little text, nothing extra is invented.

Text is capped at 900,000 UTF-8 bytes so the JSON request fits mem2's default
1 MiB body limit. A longer page is truncated at a character boundary and the
popup says so.

## Files

| File | Purpose |
| --- | --- |
| `manifest.json` | MV3 manifest: activeTab, scripting, storage, context menus. |
| `background.js` | extraction, settings, capture requests, context menu, shortcut. |
| `popup.html`, `popup.js` | preview and the two save buttons. |
| `options.html`, `options.js` | server URL, token, origin permission, health check. |
| `style.css` | shared dark UI. |
