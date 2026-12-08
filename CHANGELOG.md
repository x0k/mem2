# Changelog

All notable changes to mem2 are documented here. Versions follow [Semantic Versioning](https://semver.org/). Knope writes each section from the change files in `.changeset/`.

## 0.1.0 (2026-12-08)

### Breaking Changes

#### Client-chosen identity and verbatim captures

`POST /documents` is now a client-agnostic document store. The old `POST /capture` write route is removed (`/capture` is still the web UI's manual-capture page, but it accepts no API writes). A capture may carry an `external_id`: a stable, case-sensitive client key. The same key with a new body updates that document in place (new `seq`, derived rows replaced); the same key with the same body is a duplicate. Captures without a key keep the old content-hash identity, and the two namespaces never merge.

`url` is provenance only and is stored exactly as sent. The server no longer canonicalises it, dedupes by it, or derives an upsert target from it, so clients that want page identity send the captured URL, canonicalised, as `external_id`. Any scheme is accepted; `domain` is derived only for http(s).

A new `processing` field selects `prose` (default: normalise, chunk, index and embed) or `verbatim` (store the bytes exactly, no FTS row, no chunks, no embeddings, no tagging). Verbatim requires a non-empty `external_id`, because it has no content-hash fallback.

`matched_by` is now `none | external_id | content_hash | idempotency_key`; the old `canonical_url` value is gone. `GET /search` and `GET /documents` accept `external_id` and `url` filters.

Schema v4 adds `document.external_id` with a unique partial index per user. Existing web captures are backfilled with their URL as the key, newest row per URL only. This is a breaking change for clients that relied on URL-based upserts, so upgrade the extension and any custom clients together.

_By [@x0k](https://github.com/x0k) in [#20](https://github.com/x0k/mem2/pull/20) ([`e76bdbb`](https://github.com/x0k/mem2/commit/e76bdbb))._

### Features

#### Automatic extension settings sync

The browser extension can keep its settings document in sync automatically. When enabled, it uploads after a save and adopts a newer server copy when the Settings page opens. The switch is off by default, and the API key is never included.

_By [@x0k](https://github.com/x0k) in [#22](https://github.com/x0k/mem2/pull/22) ([`fea3203`](https://github.com/x0k/mem2/commit/fea3203))._

#### Document summaries and a generic job queue

Every document can now carry a short generated preview, written by a second background stage on the `document_job` queue. The summary is stored on the document and survives every storage tier, so a memory whose text has been discarded still has something readable to show. Search returns it as its own `summary` field next to `snippet`, and the web UI falls back to it when a hit has no text excerpt left; the archive list uses it as the card preview.

The summary worker needs `OPENAI_API_KEY` like tagging and calls the proxy's OpenAI-compatible `/chat/completions` endpoint. It is on by default and can be turned off with `MEM2_SUMMARY=0`; `MEM2_SUMMARY_MAX_CHARS`, `MEM2_SUMMARY_TIMEOUT_SECS` and `MEM2_SUMMARY_MODEL` tune the call. Schema migration 9 adds `document.summary` and queues the stage for documents that still have text, skipping verbatim and text-less tiers.

Summaries are previews, not an index: they are never written to full-text search or embedded.

_By [@x0k](https://github.com/x0k) in [#26](https://github.com/x0k/mem2/pull/26) ([`dd7bca9`](https://github.com/x0k/mem2/commit/dd7bca9))._

#### Storage tiers and age-based retention

Memories can now be moved along a monotone storage ladder to save disk space as they age. `full` keeps the original text, FTS row, chunk geometry and vectors; `archived` gzips the body and drops the FTS row while keeping vectors; `semantic` drops the body and keeps vectors; `stub` keeps only the document row, tags and hashes.

`archived -> full` is reversible without re-embedding: the chunk boundaries are preserved, so the server decompresses the body, refills the chunk text and reinserts the FTS row. Later moves discard the text for good. A document may only leave `full` once every chunk has a vector, so it cannot become invisible to both search legs; a chunkless verbatim document cannot become `semantic`.

New API:

- `POST /documents/{id}/tier` with `{"tier":"full|archived|semantic|stub"}`;
- `GET`/`PUT /api/retention` for per-user age rules (`after_days`, `target_tier`, and the same filters as `/search`), session-only;
- `POST /api/retention/apply?dry_run=1|0` to run the rules on demand.

Filters now accept several tag labels: `tags` takes a string, a comma-separated list or a JSON array, and `tag_mode=any|all` decides whether one or every label must match. Search, `/documents` and retention rules all share the same behaviour, and the web search panel and retention editor can select several labels.

A background worker applies enabled rules every `MEM2_RETENTION_INTERVAL_SECS` (default one hour). A new account starts with one enabled policy for `ephemeral` documents: archived after 7 days, semantic after 365 and stub after 730. Clearing those rules is respected on later logins. `GET /documents/{id}` now returns `storage_tier` and `body: null` once the text is gone, and the web UI has a Retention page and a tier badge.

Schema v5 adds `document.storage_tier` and `document.body_z`; schema v6 adds `retention_rule`. Existing documents migrate as `full` with no behaviour change.

_By [@x0k](https://github.com/x0k) in [#24](https://github.com/x0k/mem2/pull/24) ([`0233d67`](https://github.com/x0k/mem2/commit/0233d67))._

### Fixes

#### Use the extension icon in Settings

The Settings header now shows the same icon as the manifest and toolbar instead of a generic capture glyph.

_By [@x0k](https://github.com/x0k) in [#23](https://github.com/x0k/mem2/pull/23) ([`6112bee`](https://github.com/x0k/mem2/commit/6112bee))._

#### Pin the pipeline terminals

Capture and Skip are no longer offered in the `Add node` menu, and the terminals in an existing graph cannot be deleted. The menu now only adds checks and the decision model.

_By [@x0k](https://github.com/x0k) in [#23](https://github.com/x0k/mem2/pull/23) ([`6112bee`](https://github.com/x0k/mem2/commit/6112bee))._

#### Refresh the extension popup

The popup now matches the web app's look and reads at a glance: a branded header, a one-line connection status, the current page with size, readability and transcript chips, and a collapsible text preview. Capture, selection and highlight actions are grouped together, the site allow/block switch sits under a single rule summary, and the outbox and last capture are shown as compact status rows.

_By [@x0k](https://github.com/x0k) in [#25](https://github.com/x0k/mem2/pull/25) ([`c5e684c`](https://github.com/x0k/mem2/commit/c5e684c))._

#### Align extension notifications

Every Settings toast now shows an icon, including neutral messages, and the icon, text and dismiss button line up on the first line.

_By [@x0k](https://github.com/x0k) in [#23](https://github.com/x0k/mem2/pull/23) ([`6112bee`](https://github.com/x0k/mem2/commit/6112bee))._

#### Add the app mark and a configurable title to the web header

The web header now shows the mem2 mark next to the instance title, `mem2` by default. Set `MEM2_TITLE` to change it: the value is injected into the SPA shell and also used as the browser tab title. Up to 48 characters; unset or blank falls back to `mem2`.

The mark is larger and sits in the same rounded tile as the favicon; the favicon (web and docs) now uses the app's panel and ink colours with a hairline border, so the tab icon matches the header.

_By [@x0k](https://github.com/x0k) in [#25](https://github.com/x0k/mem2/pull/25) ([`c5e684c`](https://github.com/x0k/mem2/commit/c5e684c))._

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
