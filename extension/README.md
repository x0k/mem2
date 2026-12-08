# mem2 Capture

A small Manifest V3 extension for Chrome, Edge, Brave, Vivaldi and other
Chromium browsers. It reads pages in your browser and POSTs the extracted text to
`/documents`; the mem2 server never fetches the URL.

Pages are captured **automatically** when they finish loading. A capture
pipeline decides which pages qualify, and manual capture is always available.

## Install

The extension is a TypeScript package in the repository's pnpm workspace. The
popup and options pages are Svelte components; the MV3 service worker stays a
plain, self-contained TypeScript bundle. Build it once, then load the generated
directory:

```sh
pnpm install
pnpm --filter mem2-extension run build
```

1. Open `chrome://extensions` (or `edge://extensions`).
2. Enable **Developer mode**.
3. Choose **Load unpacked** and select `extension/dist/`.

`extension/dist/` is generated and ignored by git; rerun the build after changing
anything in `extension/src/`. Release archives contain the same files; unzip
`mem2-extension-X.Y.Z.zip` and select the extracted directory. The release also
publishes a signed `mem2-extension-X.Y.Z.crx` for managed installs; see
[Releases](/releases/#signed-crx). For development,
`pnpm --filter mem2-extension run verify` runs the `oxfmt` check, type-checks and
lints the sources, builds the bundle and runs the Vitest suite. The build also
compiles the shared `urlcanon` crate to WebAssembly, so it needs `cargo`, the
`wasm32-unknown-unknown` target and `lld` (the Nix dev shell provides them). Node
26 or newer is required for the tests, which use the built-in `URLPattern`.

### Shared URL canonicalisation

Page identity uses the `urlcanon` crate at the repository root, the same code the
server uses for the `domain` filter. `scripts/build.mjs` compiles it to
`extension/src/urlcanon.wasm` before bundling; the module is generated and
ignored by git, so a build always matches the crate. That needs `cargo`, the
`wasm32-unknown-unknown` target and `lld` (the Nix dev shell provides them). To
rebuild the module without building the extension:

```sh
pnpm --filter mem2-extension run urlcanon:build
```

The module is inlined into the worker and compiled synchronously: Chrome forbids
top-level await in a service worker, so Vite's async wasm imports cannot be used.

## Develop

Run the watch build while editing:

```sh
pnpm --filter mem2-extension run dev   # or `mk extd` at the repository root
```

It rebuilds `extension/dist/` when a TypeScript or Svelte file changes, and
recopies the HTML, CSS, icons and manifest when those change. It also recompiles
`extension/src/urlcanon.wasm` when `urlcanon/`, `Cargo.toml` or `Cargo.lock`
changes. A watch build is
marked **`[dev] mem2 Capture`** in the manifest, the toolbar tooltip and the
page titles, so it stays distinguishable from an installed release. Use
`node scripts/build.mjs --dev` for a one-off development build with the same
marker. Chrome has no extension hot reload, so what to reload depends on what
changed:

- **Popup or options** — close and reopen the popup, or reload the options tab.
  The rebuilt page bundle is picked up by the tab; the extension itself does not
  need a reload. Opening `chrome-extension://<id>/popup.html` or
  `chrome-extension://<id>/options.html` in a tab keeps DevTools open between
  reloads.
- **Worker, manifest, icons or the wasm module** — click the reload icon for
  **mem2 Capture** on `chrome://extensions`.
- **Page-side code** — the extractors and highlighter are serialised from the
  worker by `chrome.scripting.executeScript`, so there is no content script to
  reinstall: the next capture or highlight uses the new worker. Reload the page
  only if the highlighter toolbar is already open there.

The service worker's DevTools (the **service worker** link on
`chrome://extensions`) keeps the console and network log for capture, outbox
retries and decisions. The popup and options pages have their own DevTools;
right-click the page and choose **Inspect**.

## Configure

Open the extension's **Settings**, choose the **Connection** tab, enter the mem2
base URL (`http://127.0.0.1:8799` by default) and an API key, then **Save**.
Settings are grouped into tabs: Connection, Capture, Backup and About. The
Capture tab holds both the automatic-capture switch and timing, and the pipeline
editor below them.

Create the key in the mem2 web UI under **Settings → API keys**. It is an extension credential:
it can capture and search, but it cannot list, mint or revoke other keys. That
is why the extension does not use `MEM2_TOKEN` or a browser session.

Use the URL you would open in a browser, for example `https://mem.example`.
Keep the key out of the URL. **Test connection** calls `/health` and `/api/me`
and shows a Connected card with the schema version, document count and the user
the key belongs to; a rejected key is reported in place, with a failed card and
a toast. **Create API key** goes straight to the key page on the configured
server.

Automatic capture needs access to every http(s) page, so that permission is
granted at install time. The API key is stored with `chrome.storage.local` in
this browser profile; it is not synced and is only sent to the configured
server.

**Backup** exports the capture pipeline, connection settings and uploaded site
registries as JSON and imports them into another profile. It can also store the
same payload on the mem2 server as one `verbatim` document under the client key
`mem2-extension/settings`, and restore it from there. The API key is never
included in an export or a server backup, and an import keeps the key already
configured. An imported graph is validated before it replaces the current one.

## Capture pipeline

Automatic capture is a small graph, edited on the **Capture** tab in Settings
below the timing controls. It is drawn with [SvelteFlow](https://svelteflow.dev)
and stored with the rest of the settings in `chrome.storage.local`. A fresh
install starts with a small graph that only contains nodes that do something:

```
Page loaded → Global blocklist ─ Matched → Skip
                    └ Not matched → Recapture window ─ Pass → Global allowlist ─ Matched → Capture
                                                            └ Fail → Skip              └ Not matched → YouTube matcher
                                                                                                          ├ Matched → Capture
                                                                                                          └ Not matched → Readability
                                                                                                                            → Decision
                                                                                                                              ├→ Capture
                                                                                                                              └→ Skip
```

Each node has named outputs. Drag from an output dot to the next node; a matcher
can send `Matched` and `Not matched` to different places, so the graph may branch
and the paths may merge. The editor refuses to save a graph with a missing
required output, a cycle, an unusable URL pattern, or no `Capture` terminal. The
worker waits **Wait before reading** seconds before the first page read, which
gives client-rendered pages time to settle.

- **Global blocklist** and **Global allowlist** — ordinary **URL matcher** nodes
  with fixed ids, pre-wired into every graph and protected from deletion. A
  blocklist **Matched** skips at once; the blocklist's **Not matched** passes the
  recapture window and then the allowlist, whose **Matched** captures at once and
  whose **Not matched** joins the normal path. Both hold URLPattern strings, one
  per line, and the popup's Never capture and Always allow buttons edit them. The
  blocklist also checks every uploaded site list, so uploads apply without extra
  wiring.
- **URL matcher** — full
  [`URLPattern`](https://developer.mozilla.org/docs/Web/API/URLPattern) strings,
  one per line. `Matched` and `Not matched` are plain wiring: connect `Matched`
  to Skip for a blocklist, or to Capture for an allowlist. The default graph uses
  one for YouTube video URLs. Uploaded site lists are checked by the Global
  blocklist, not by individual matchers.
- **Recapture window** — sits between the blocklist and the allowlist and fails
  pages already captured within the configured window, so an allowlist capture
  cannot repeat one. Blocklisted pages skip before it. This failure is silent and
  is not written to the skip log.
- **Readability** — reads the page and applies three adjustable thresholds:
  minimum characters, minimum paragraphs, and maximum link density. 0 disables the
  character or paragraph check; 100% disables the link check. It also rejects
  login forms and pages with no readable text.
- **Decision model** — asks the server about the page. `Keep` continues, `Skip`
  stops, and an unconnected `Unsure` output falls back to `Keep`.
- **Capture** and **Skip** — terminals. The page is sent only when the graph
  reaches `Capture`. A Skip terminal may carry its own reason; otherwise the
  reason from the check that failed is used.

Some guards are not nodes: non-http(s) URLs, private/local addresses and the mem2
server itself are always skipped automatically. Manual capture bypasses the whole
graph.

The **Always allow** and **Never capture** buttons in the popup edit the pinned
global lists for the current host. **Never capture** adds the host and its
subdomains to the blocklist and removes them from the allowlist. **Always allow**
does the reverse.

### Site lists (registries)

A registry is a small JSON file for a set of sites, usually a language or region.
Select the **Global blocklist** node and upload the file under **Site lists**.
The lists are checked by that node after its inline patterns, so every uploaded
list guards automatic capture. A listed page skips before the recapture window;
remove it from the blocklist to capture it, and the allowlist only sees pages the
blocklist did not match. Uploading a file with the same name again replaces
the previous one. It is stored in the browser profile, never bundled with the
extension, and can be included in a settings backup. Starter lists live in
[`registries/`](../registries/) in this repository; they are not loaded
automatically.

```json
{
  "Webmail": [{ "hostname": "mail.example.com" }, { "hostname": "*.mail.example.com" }],
  "Search": [{ "hostname": "*.example.org", "pathname": "/search*" }, "https://example.net/docs/*"]
}
```

The file name is the registry name, so `en.json` becomes `en`. Top-level keys
are categories: they only group entries inside the file, and the extension
flattens them. Each entry is either a
[`URLPattern`](https://developer.mozilla.org/docs/Web/API/URLPattern) input
object or a full URLPattern string. The apex and its subdomains are separate
patterns: `{ "hostname": "example.com" }` does not match `www.example.com`, so
list both when you mean both. A site list only affects automatic capture; the
popup, context menu and keyboard shortcut still capture pages manually.

### Readability and decisions

The default graph puts the browser-side gates before any page read. A blocked
page is never extracted. The `Readability` node then uses the generic extractor's
report: whether it found `<main>`/`<article>`, how much text there is, link
density, paragraph count and whether the page has a password field. Feeds,
dashboards and login screens fail here even when no registry names them.
Site-specific extractors (currently YouTube) are trusted and pass this node,
because the adapter has already identified durable content.

The `Decision model` node sends the URL, title and readability numbers to
`/decide`. Its optional **Prompt** setting adds guidance to the server's capture
question; the allowed `keep` / `skip` / `unsure` answers stay fixed. The server's
`MEM2_CAPTURE_DECISIONS` setting decides whether the model
is actually called (`off`, `ambiguous` or `all`). The answer is one closed
`keep` / `skip` / `unsure` label; `Keep` continues, `Skip` stops, and an
unconnected `Unsure` output falls back to `Keep`. A timeout, a missing API key or
an unavailable server means `unsure`, and the local gates win. Removing the node
from the graph disables the browser-side decision request entirely.

The decision request contains no page text. The URL is reduced to its path
(no query string or fragment), so search terms and tokens in a query string are
not sent. Decisions are cached in session storage by that URL, so reloading the
same page does not ask twice. Site-specific extractors never call `/decide`,
because the adapter has already identified durable content.

## Use

The toolbar icon is a status light for the current tab. Hover it for the exact
reason, or open the popup for the full preview.

| Icon                 | Meaning                                                           |
| -------------------- | ----------------------------------------------------------------- |
| Undotted favicon     | Automatic capture is off, or the extension is not connected.      |
| Green dot            | This page qualifies for automatic capture.                        |
| Green dot, `✓` badge | The page was captured.                                            |
| Amber dot, `…` badge | The capture is being read or is waiting in the outbox.            |
| Gray dot, `–` badge  | A local rule, the recapture window or the page itself skipped it. |
| Red dot, `!` badge   | The last attempt failed, or the API key was rejected.             |

The icon is per tab, so switching back to a page shows its own state. Manual
capture updates it immediately, even when the page would not be captured
automatically.

- **Automatic** — navigate normally. The popup's **Last capture** line shows the
  most recent result.
- **Toolbar popup** — previews the page, says whether it qualifies for automatic
  capture, and has **Capture now** / **Save selection** / **Highlight page**
  overrides.
- **Context menu** — right-click a page or a selection and choose
  **Save page to mem2** / **Save selection to mem2**.
- **Keyboard** — <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
  (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) captures the page;
  <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd>
  (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd>) saves the selection. Change both
  at `chrome://extensions/shortcuts`.

Manual capture bypasses the pipeline and flashes a green badge on success, red
on failure. Automatic capture is silent apart from the popup summary.

### Outbox

A capture that fails because the server is unreachable, restarting or returning a
retryable error (timeout, `429`, `5xx`) is stored in a durable outbox instead of
being lost. The worker retries it with the same idempotency key, so a request the
server already accepted cannot become a duplicate. Retries back off from 30
seconds to six hours; a page capture replaces an older queued copy of the same
URL, and a changed body gets a fresh key. The queue is capped at 100 items.

The popup shows how many captures are waiting and a **Retry now** link. Draining
stops at the first retryable failure so an unreachable server does not get a
burst of requests. A permanent rejection (`400`, `413`, an invalid URL) is not
queued: it is reported and the page is skipped for the recapture window.

A rejected API key (`401`/`403`) is different: captures already in the outbox
stay queued, but retries stop until the key changes. The popup says **API key
revoked or invalid — open mem2 → Settings → API keys**, and saving a new key in Settings
re-arms the outbox.

### Highlights

**Highlight page** in the popup puts a small toolbar on the page. Select text to
mark it; the toolbar counts the passages. **Save to mem2** sends them as one
note (`source_type: "note"`) with a numbered list and a `Source: <page URL>`
line. **Clear** removes the marks but keeps the toolbar; **Cancel** removes both.
Saving uses the same outbox as every other capture, so highlights are not lost
when the server is down.

Marks live only in the current page view: a reload clears them. The highlight
text is sent only when Save is pressed.

### Page vs. selection

**Save page** sends the readable text plus the page URL, and uses that visited URL
— canonicalised by the shared `urlcanon` module — as the capture's `external_id`.
It deliberately ignores `<link rel="canonical">`: the page controls that link, and
using it as identity lets a page move or overwrite a document you did not visit.
Capturing the same page again refreshes that document in place, which is the
intended behaviour for a page that changed.

**Save selection** sends the selected text as a note without a URL or
`external_id`, with `Source: <page URL>` in the body. Sending the page URL as the
key would replace the full-page document with just the selection.

## YouTube

On a watch, shorts, live, embed or `youtu.be` page, mem2 Capture reads the player
metadata and fetches the captions from the page's own session. The document is
stored as `source_type: "video"` with the canonical
`https://www.youtube.com/watch?v=<id>` URL as its `external_id`, so different
link forms refresh one document rather than creating duplicates.

The body contains the channel, duration, publication date, description and a
timestamped transcript. Caption tracks are chosen by browser language, preferring
a manual track over an auto-generated one. Videos without captions are stored with
their metadata and `Transcript: unavailable`; the popup shows
`transcript: en (auto)`, `transcript: de`, or `no transcript`.

YouTube home, search, channel, playlist and other non-video pages fall through
the YouTube node's `Fail` output; the default Readability gate rejects them as
link-heavy. The transcript is read from the player response and
`get_panel` data inside the page, not by scraping the visible panel, so it also
works during in-page navigation between videos. A short video is captured even
below the readability threshold, because the transcript is more meaningful than
the page chrome.

## What is extracted

The generic adapter removes scripts, navigation, forms, sidebars and other
boilerplate, prefers `<main>` or the largest `<article>`, and collapses the
remaining block text. It keeps the page title (`og:title`/`<title>`) and URL, and
reports the quality numbers used by the gate. YouTube video pages use the
metadata-and-transcript reader described above instead of the generic page text.

Extraction is an adapter registry (`adapters/`). Every adapter returns the same
normalised document (`adapter`, `trusted`, `title`, `url`, `canonicalUrl`,
`sourceType`, `text`, `quality`), so the worker does not contain site branches.

Text is capped at 900,000 UTF-8 bytes so the JSON request fits the server's default
1 MiB body limit. A longer page is truncated at a character boundary and the
result says so. `chrome://` pages, the extension's own pages and local files
cannot be scripted and are never captured.
