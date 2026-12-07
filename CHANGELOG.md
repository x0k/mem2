# Changelog

All notable changes to mem2 are documented here. Versions follow [Semantic Versioning](https://semver.org/). Knope writes each section from the change files in `.changeset/`.

## 0.0.4 (2026-12-07)

### Features

#### Delete all memories from account settings

The Account page has a danger zone with a confirmed “Delete all memories” action. It calls `DELETE /documents` to remove the signed-in user's documents, chunks, embeddings, tags and idempotency records in one transaction. Other users' archives and API keys are left untouched.

_By [@x0k](https://github.com/x0k) in [#19](https://github.com/x0k/mem2/pull/19) ([`c2ad549`](https://github.com/x0k/mem2/commit/c2ad549))._

#### Rework the capture pipeline into one matcher kind

The capture pipeline now has a single URL matcher instead of separate site switch, site list and YouTube nodes. The global blocklist and allowlist are pinned URL matchers that the popup's quick rules edit, and connections express intent: a blocklist match can go to Skip while an allowlist match goes to Capture.

Saved pipelines migrate automatically. The blocklist runs before the recapture window and the allowlist after it, so an allowlisted page still respects the window. Empty matchers are valid, and imported graphs that lack the pinned lists are repaired.

_By [@x0k](https://github.com/x0k) in [#17](https://github.com/x0k/mem2/pull/17) ([`c6d5a03`](https://github.com/x0k/mem2/commit/c6d5a03))._

#### Tune the readability gate and add a decision prompt

The Readability node now exposes its thresholds: minimum characters, minimum paragraphs and maximum link density. Set a value to 0 (or link density to 100%) to disable that check. Login forms and pages with no readable text are still always rejected.

The Decision model node has an optional Prompt that is sent with the URL, title and readability numbers to `/decide`. It adds guidance to the server's capture question, while the keep, skip and unsure answers stay fixed.

_By [@x0k](https://github.com/x0k) in [#17](https://github.com/x0k/mem2/pull/17) ([`c6d5a03`](https://github.com/x0k/mem2/commit/c6d5a03))._

## 0.0.3 (2026-12-07)

### Features

#### Redesign the extension options and pipeline editor

The options page is now a desktop-first tabbed window — Connection, Capture, Backup and About — with a readable narrow layout. Automatic capture and the pipeline share one tab, and switching tabs no longer resets the graph viewport or loses edges.

The capture pipeline gains a **Site switch** node with ordered URLPattern cases and a required Other output, so YouTube or any other site can take its own branch. Creating a site rule builds the matching site-list and blocklist nodes on demand, and site lists, registries and node settings are managed in the inspector with a clear selection state and a single delete action.

Development builds are marked with a `[dev]` prefix in the toolbar tooltip and page titles, and page icons are generated from the Lucide set instead of being loaded at runtime.

_By [@x0k](https://github.com/x0k) in [#11](https://github.com/x0k/mem2/pull/11) ([`3044117`](https://github.com/x0k/mem2/commit/3044117))._

#### Show the newest captures by default

The home page now opens on a single **Latest** panel below Search: newest captures first, with infinite scroll and the same card layout as search results. Typing a query turns that panel into **Results**; clearing it brings the archive back.

`GET /documents` now accepts the same `source_type`, `domain`, `since`, `until` and `tag` filters as `/search`, so a filtered archive listing narrows the same way a filtered search does. Both endpoints share one filter parser.

_By [@x0k](https://github.com/x0k) in [#13](https://github.com/x0k/mem2/pull/13) ([`83c4d01`](https://github.com/x0k/mem2/commit/83c4d01))._

#### Editable tag kinds and variants

The Topics page now edits the whole tagging taxonomy instead of one label list. Each kind has a slug, a title, instructions, a required flag and a closed set of variants; users can add, remove and reorder kinds and variants. The tagging worker asks one choice question per kind and stores only the configured variants.

The Tags page keeps the observed tags, so renaming or removing a label still changes every document that carries it. `/topics` manages configuration and `/labels` manages what is actually attached.

`GET /taxonomy` and `PUT /taxonomy` replace the old `/topics` endpoints. The built-in seed is unchanged: the `topic` kind from `MEM2_TOPICS`, plus durability and language. Existing databases migrate their topic list into the new tables without relabelling documents.

_By [@x0k](https://github.com/x0k) in [#14](https://github.com/x0k/mem2/pull/14) ([`2067b86`](https://github.com/x0k/mem2/commit/2067b86))._

## 0.0.2 (2026-12-07)

### Fixes

#### Search as you type

The Search page no longer needs a Search button. Typing, changing a filter, or switching mode runs the query after a 300 ms pause; an in-flight request is aborted when the input changes, and an empty query clears the results without calling the API.

_By [@x0k](https://github.com/x0k) in [#3](https://github.com/x0k/mem2/pull/3) ([`491efcb`](https://github.com/x0k/mem2/commit/491efcb))._

#### Give the extension a status icon and a clearer name

The browser extension is now called **mem2 Capture** and uses the docs favicon for its toolbar icon. The icon is a per-tab status light: a green dot means the page qualifies for automatic capture, `✓` means captured, `…` means it is being read or queued, `–` means a rule skipped it, and `!` means the attempt failed or the API key was rejected. Hovering the icon shows the reason.

The popup also leads with a page-status callout, groups the capture buttons into one primary action and two secondary actions, and gives connection errors their own padded strip instead of loose text.

_By [@x0k](https://github.com/x0k) in [#5](https://github.com/x0k/mem2/pull/5) ([`d0b53e7`](https://github.com/x0k/mem2/commit/d0b53e7))._

#### Fix the extension options page

The options page crashed on load with `Uncaught ReferenceError: process is not defined`. Vite does not replace `process.env.NODE_ENV` in library mode, and the Svelte Flow dependency reads it at runtime, so the released bundle shipped the reference to the browser. The extension build now pins it to `production`.

_By Roman Krasilnikov ([`6ac5146`](https://github.com/x0k/mem2/commit/6ac5146))._

#### Manage topics per user

Topics are no longer a single server-wide list. Each user gets their own `user_topic` rows, seeded from `MEM2_TOPICS` the first time they open the Tags page, and the tagging worker now asks the decisions model for the document owner's labels.

The Tags page gains a Topics editor: add, describe, and remove labels, with the same 2–12 entries and `[a-z0-9_-]` rules as the environment variable. `GET /topics` and `PUT /topics` expose the same list over the API.

Manual per-document tags are retired: the only user-managed vocabulary is the topic list. Existing `kind = 'user'` rows are converted during the schema migration — their labels join the owner's topic list and the documents keep them as `topic` tags.

_By [@x0k](https://github.com/x0k) in [#4](https://github.com/x0k/mem2/pull/4) ([`fcd94a6`](https://github.com/x0k/mem2/commit/fcd94a6))._

#### Make release notes link to their pull requests and authors

Knope now renders each change with the pull request, commit and author that introduced it, so the changelog and release pull request read like release notes rather than a plain list. Soft-wrapped change file paragraphs are joined before release so GitHub does not turn every source line into a hard break.

_By [@x0k](https://github.com/x0k) in [#6](https://github.com/x0k/mem2/pull/6) ([`e1c0fac`](https://github.com/x0k/mem2/commit/e1c0fac))._

#### Move API keys into Settings

API keys now live on `/account` under **Settings → API keys**, next to the session and instance panels. `/keys` redirects to `/account`, so bookmarks and older browser-extension builds that open that URL keep working.

_By [@x0k](https://github.com/x0k) in [#3](https://github.com/x0k/mem2/pull/3) ([`491efcb`](https://github.com/x0k/mem2/commit/491efcb))._

#### Split capture and discovery out of the search page

The web UI now serves search at `/`, capture at `/capture`, and web discovery at `/discover`, each with its own navigation entry. Previously all three panels were stacked on the home route, so the page mixed a read-only search with two write flows and offered two look-alike search boxes with different behaviour.

_By [@x0k](https://github.com/x0k) in [#3](https://github.com/x0k/mem2/pull/3) ([`491efcb`](https://github.com/x0k/mem2/commit/491efcb))._

## 0.0.1 (2026-12-06)

### Features

#### Initial release

mem2 is a private, searchable second memory. This first release includes the Rust service with SQLite and Postgres backends, OIDC and forward-auth login, per-user documents, tags and API keys, the SvelteKit SPA and the browser extension.
