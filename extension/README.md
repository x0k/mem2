# mem2 Capture

A small Manifest V3 extension for Chrome, Edge, Brave, Vivaldi and other
Chromium browsers. It reads pages in your browser and POSTs the extracted text to
`/capture`; the mem2 server never fetches the URL.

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
`pnpm --filter mem2-extension run verify` type-checks the sources, builds the
bundle and runs the Vitest suite. Node 24 or newer is required for the tests,
which use the built-in `URLPattern`.

## Develop

Run the watch build while editing:

```sh
pnpm --filter mem2-extension run dev   # or `mk extd` at the repository root
```

It rebuilds `extension/dist/` when a TypeScript or Svelte file changes, and
recopies the HTML, CSS, icons and manifest when those change. A watch build is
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
- **Worker, manifest or icons** — click the reload icon for **mem2 Capture** on
  `chrome://extensions`.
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
registries as JSON and imports them into another profile. The API key is never
included in an export and an import keeps the key already configured. An imported
graph is validated before it replaces the current one.

## Capture pipeline

Automatic capture is a small graph, edited on the **Capture** tab in Settings
below the timing controls. It is drawn with [SvelteFlow](https://svelteflow.dev)
and stored with the rest of the settings in `chrome.storage.local`. A fresh
install starts with a small graph that only contains nodes that do something:

```
Page loaded → Recapture window → Site switch ─ YouTube ──────────────┐
                                      └ Other → Readability          │
                                                  → Decision model ─┤
                                                                     ├→ Capture
                                                                     └→ Skip
```

Each node has named outputs. Drag from an output dot to the next node; a filter
can send `Pass` and `Fail` to different places, so the graph may branch and the
paths may merge. The editor refuses to save a graph with a missing required
output, a cycle, an unusable URL pattern, an empty switch case, or no `Capture`
terminal. The worker waits **Wait before reading** seconds before the first page
read, which gives client-rendered pages time to settle.

- **URL rule** — full
  [`URLPattern`](https://developer.mozilla.org/docs/Web/API/URLPattern) strings,
  one per line. A block rule fails matching pages; an allow rule fails pages that
  do not match. An empty allow rule fails every page.
- **Site switch** — an ordered list of routes, each with a name and URL patterns.
  The first matching case wins; pages that match no case follow the **Other**
  output. Use it to give YouTube (or any other site) its own branch. A case with
  no patterns is dropped on save.
- **Site list** — applies an uploaded registry (see below). A registry match
  fails the node unless the URL also matches one of the node's override patterns.
  Upload and remove registries in this node's settings panel; there is no
  separate Site registries section.
- **YouTube video** — fails YouTube home, search, channel and other non-video
  pages.
- **Recapture window** — fails pages already captured within the configured
  window. This failure is silent and is not written to the skip log.
- **Minimum characters** and **Readability** — read the page and fail short or
  low-quality pages. Readability also rejects link-heavy pages, login forms and
  pages with no article-like text.
- **Decision model** — asks the server about the page. `Keep` continues, `Skip`
  stops, and an unconnected `Unsure` output falls back to `Keep`.
- **Capture** and **Skip** — terminals. The page is sent only when the graph
  reaches `Capture`. A Skip terminal may carry its own reason; otherwise the
  reason from the filter that failed is used.

Some guards are not nodes: non-http(s) URLs, private/local addresses and the mem2
server itself are always skipped automatically. Manual capture bypasses the whole
graph.

The **Always allow** and **Never capture** buttons in the popup edit the graph
for the current host. **Never capture** adds the host and its subdomains to every
block rule, and creates a blocklist node when the graph has none. **Always allow**
removes them from every block rule and adds them to allow rules and site-list
overrides, creating a Site list node when no place exists to store the override.

### Site lists (registries)

A registry is a small JSON file for a set of sites, usually a language or region.
Add a **Site list** node to the pipeline and upload the file in its settings
panel; uploading a file with the same name again replaces the previous one. It is
stored in the browser profile, never bundled with the extension, and can be
included in a settings backup. Starter lists live in
[`registries/`](../registries/) in this repository; they are not loaded
automatically.

```json
{
  "Webmail": [
    { "hostname": "mail.example.com" },
    { "hostname": "*.mail.example.com" }
  ],
  "Search": [
    { "hostname": "*.example.org", "pathname": "/search*" },
    "https://example.net/docs/*"
  ]
}
```

The file name is the registry name, so `en.json` becomes `en`. Top-level keys
are categories: they only group entries inside the file, and the extension
flattens them. Each entry is either a
[`URLPattern`](https://developer.mozilla.org/docs/Web/API/URLPattern) input
object or a full URLPattern string. The apex and its subdomains are separate
patterns: `{ "hostname": "example.com" }` does not match `www.example.com`, so
list both when you mean both. A registry only removes pages from automatic
capture; the popup, context menu and keyboard shortcut still capture them
manually. A Site list node's override patterns can pass a listed page, and the
graph order decides which rule runs first.

### Readability and decisions

The default graph puts the browser-side gates before any page read. A blocked
page is never extracted. The `Readability` node then uses the generic extractor's
report: whether it found `<main>`/`<article>`, how much text there is, link
density, paragraph count and whether the page has a password field. Feeds,
dashboards and login screens fail here even when no registry names them.
Site-specific extractors (currently YouTube) are trusted and pass this node,
because the adapter has already identified durable content.

The `Decision model` node sends the URL, title and readability numbers to
`/decide`. The server's `MEM2_CAPTURE_DECISIONS` setting decides whether the model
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

| Icon | Meaning |
| --- | --- |
| Undotted favicon | Automatic capture is off, or the extension is not connected. |
| Green dot | This page qualifies for automatic capture. |
| Green dot, `✓` badge | The page was captured. |
| Amber dot, `…` badge | The capture is being read or is waiting in the outbox. |
| Gray dot, `–` badge | A local rule, the recapture window or the page itself skipped it. |
| Red dot, `!` badge | The last attempt failed, or the API key was rejected. |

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

**Save page** sends the readable text plus the page URL. Capturing the same URL
again refreshes that document in place, which is the intended behaviour for a
page that changed.

**Save selection** sends the selected text as a note without a URL field, with
`Source: <page URL>` in the body. Sending the page URL as the document URL would
trigger mem2's canonical-URL refresh and replace the full page with the selection.

## YouTube

On a watch, shorts, live, embed or `youtu.be` page, mem2 Capture reads the player
metadata and fetches the captions from the page's own session. The document is
stored as `source_type: "video"` with the canonical
`https://www.youtube.com/watch?v=<id>` URL, so different link forms refresh one
document rather than creating duplicates.

The body contains the channel, duration, publication date, description and a
timestamped transcript. Caption tracks are chosen by browser language, preferring
a manual track over an auto-generated one. Videos without captions are stored with
their metadata and `Transcript: unavailable`; the popup shows
`transcript: en (auto)`, `transcript: de`, or `no transcript`.

Automatic capture ignores YouTube home, search, channel, playlist and other
non-video pages. The transcript is read from the player response and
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

## Files

| File | Purpose |
| --- | --- |
| `src/manifest.json` | MV3 manifest: host permissions, scripting, storage, alarms, context menus. |
| `src/types.ts` | shared settings, pipeline, queue, registry, capture and message types. |
| `src/settings.ts` | defaults, pattern matching, pipeline validation, seen/skip/last storage. |
| `src/pipeline.ts` | DAG execution, page-dependent nodes, quick site rules. |
| `src/pipeline-ui.ts` | pipeline ↔ SvelteFlow conversion and node labels for the options editor. |
| `src/queue.ts` | durable outbox: dedupe, backoff, alarm scheduling, retry limits. |
| `src/policy.ts` | user-uploaded site registries: validation, storage, compiled matching. |
| `src/quality.ts` | readability gate and the compact quality summary sent to `/decide`. |
| `src/decision.ts` | URL-only `/decide` client, session cache, fail-open behaviour. |
| `src/highlighter.ts` | page-side highlight mode: floating toolbar, marks, save-as-note. |
| `src/adapters/index.ts` | adapter registry and document reading. |
| `src/adapters/generic.ts` | generic readable-page extractor and selection reader. |
| `src/adapters/youtube.ts` | YouTube page-side transcript extractor and adapter. |
| `src/background.ts` | pipeline execution, outbox, site rules, menus, shortcuts. |
| `src/youtube.ts` | YouTube URL parsing, canonical links, transcript grouping and document building. |
| `src/popup.html`, `src/popup.ts`, `src/Popup.svelte` | preview, policy/quality verdict, site rules, outbox, last result. |
| `src/options.html`, `src/options.ts`, `src/Options.svelte` | tabbed settings page, SvelteFlow pipeline editor, site lists, backup, health check. |
| `src/PipelineEditor.svelte`, `src/PipelineNode.svelte` | graph editor, node configuration and custom node rendering. |
| `svelte.config.js` | Svelte compiler options for the popup and options pages. |
| `src/style.css` | shared dark UI. |
| `scripts/build.mjs` | Vite build: one script and one extracted stylesheet per Svelte page entry, then copies the static files. |
| `test/*.test.ts` | Vitest tests for pipeline execution, policy, queue/backoff, decisions, readability and `dist/`. |
| `dist/` | generated load-unpacked extension (`background.js`, pages, manifest). |
