# mem2 Capture

A browser extension for Chromium browsers (Chrome, Edge, Brave, Vivaldi) and
Firefox that saves pages, selections, highlights, and YouTube transcripts to
your [mem2 server](https://github.com/x0k/mem2) as you read. Pages are read
in your browser; only what you (or the automatic rules) choose to save is
sent to the server. One source tree builds both packages — the bundles are
identical, only the manifest differs (`dist/` for Chromium,
`dist-firefox/` for Firefox).

For the full guide to captures, rules, and troubleshooting, see the mem2
documentation's [Capturing pages](https://x0k.github.io/mem2/capturing/)
page. This file covers installing and connecting.

## Install

Download `mem2-extension-<version>.zip` from the
[GitHub releases](https://github.com/x0k/mem2/releases), unzip it, then:

1. Open `chrome://extensions` (or your browser's equivalent).
2. Enable **Developer mode**.
3. Choose **Load unpacked** and select the unzipped folder.

For Firefox, download `mem2-extension-<version>-firefox.zip` instead, unzip
it, then:

1. Open `about:debugging#/runtime/this-firefox`.
2. Choose **Load Temporary Add-on…** and select the unzipped folder's
   `manifest.json`.

A temporary add-on disappears when Firefox restarts; a permanent install
needs the package signed by Mozilla (AMO), which the release zip is shaped
for but signing is not part of the release flow.

To build from a checkout instead:

```sh
pnpm install
pnpm --filter mem2-extension run build          # Chromium + Firefox
# …or just one: build:chrome / build:firefox
```

then load `extension/dist/` (or `extension/dist-firefox/`) the same way.

## Connect

1. In the mem2 web app, go to **Settings → API keys** and create a key for
   the extension. Copy it — it is shown only once. (This is deliberately not
   your sign-in token: the key can capture and search, but cannot manage
   other keys.)
2. In the extension's **Settings → Connection**, enter your server address
   (for example `http://127.0.0.1:8799`) and the key, then save.
3. Use **Test connection** to confirm the server answers and the key is
   accepted. It shows your document count and which account the key belongs
   to.

The key is stored only in this browser profile; it is never synced and is
only sent to the server you configured. Use an `https://` address for any
server outside your own machine.

## Using it

- **Automatic capture** (on by default once connected) saves article-like
  pages as they load, and skips feeds, dashboards, login screens, and
  browser-internal pages. The toolbar icon shows what happened on the
  current tab; the popup says why a page was skipped.
- **Manual capture** always works: the popup's **Capture now** /
  **Save selection** / **Highlight page**, the right-click menu, or
  `Ctrl+Shift+M` / `Ctrl+Shift+U`
  (`chrome://extensions/shortcuts` to change them).
- **This site** rules: the popup's **Always allow** / **Never capture**
  buttons set per-site behaviour with one click.
- **Shaping the rules:** **Settings → Capture** edits how automatic capture
  decides — wait time, visit grouping, site patterns, readability thresholds
  — as a visual diagram. The defaults are fine for most people.
- **If the server is down**, captures queue in the browser and send
  automatically when it returns; the popup shows the count waiting.
- **Settings backup** (**Settings → Backup**) exports your rules and
  connection settings (never the API key) to a file or to your mem2 server,
  for moving to another browser profile.

## For contributors

`pnpm --filter mem2-extension run verify` formats, type-checks, lints,
builds (both targets), and tests the extension. `… run dev` watch-builds
into `extension/dist/` (marked `[dev]`; `… run dev:firefox` watches
`extension/dist-firefox/`); after changing background code, click the
extension's reload icon on `chrome://extensions` (or Reload on
`about:debugging` in Firefox). The build needs the Rust toolchain with the
`wasm32-unknown-unknown` target and `lld` (the Nix dev shell provides
them).
