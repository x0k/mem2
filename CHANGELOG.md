# Changelog

All notable changes to mem2 are documented here. Versions follow [Semantic Versioning](https://semver.org/). Knope writes each section from the change files in `.changeset/`.

## 0.2.3 (2026-12-15)

### Features

#### Web search (Discover) is a public API, and the desktop GUI gains it

`POST /api/internal/discover` moves to `POST /api/v1/discover` — the session-only internal path is retired. Like `/api/v1/decide`, the route now accepts a bearer credential (`MEM2_TOKEN`, an OIDC JWT, or an API key) as well as a browser session, so standalone clients can run web search; a bearer key may therefore spend upstream search quota, the one capability that crossed over from the session-only surface. Everything else internal (keys, consolidation, the deriving create) stays session-only. The bundled web app is the only internal consumer and ships in lockstep, so no client-visible breakage remains.

With discover public, the desktop GUI's search page gains the same three-state **Web results** toggle as the web app (off / below / two columns, persisted locally): web results appear beside the memory cards for the same query, and **Capture** saves one through the GUI's usual `POST /api/v1/documents` path. The panel itself moves into the shared `mem2-ui` package with its transport (web-search call, capture call, failure formatting) and copy injected by each host, so the web app and the GUI now render — and test — one implementation. The search block above it (mode/filter form, category chips, request derivation, debounce, discover toggle and layout) moves into the same package as a shared `SearchPanel` for the same reason: both apps now keep only their transport and copy wiring, and the web app's category chips show the server's used labels like the GUI's do instead of a fixed variant list.

_By [@x0k](https://github.com/x0k) in [#69](https://github.com/x0k/mem2/pull/69) ([`a7a4d27`](https://github.com/x0k/mem2/commit/a7a4d27))._

#### User controls for YouTube subtitle fetching

Subtitle fetching no longer decides languages and failures on the user's behalf. The fetch runs with `--ignore-errors` appended, so one language failing (no such track, HTTP 429) no longer aborts the remaining `--sub-langs` downloads — a missing `en` track now falls through to `ru` instead of failing the whole fetch. Among downloaded tracks, the new `tools.subtitle_languages` preference list (default `en, ru`, editable in Collect → Settings) picks the winner: an original-language track in a preferred language first, then translations into the preferred languages — a Russian original beats an English auto-translation, a German original yields its English translation. When a requested transcript cannot be obtained at all, the entry is now skipped without being recorded (retried on the next poll/import) instead of being sealed forever as metadata-only; the new per-source `on_transcript_error: fallback` option restores metadata-only captures. The Capture page's format cards gain inline controls (a subtitle segmented control — off / skip & retry / keep metadata — and preferred languages on the Takeout card, with help behind question-icon popups; OCR mode on Scanned PDFs; transcription language on Audio), shows a live log tail while importing, keeps its queue/results/busy state in the app store so navigating away and back no longer loses the import's progress indication, and gains cooperative cancellation (task abort signal → backend watch flag checked between items) on both the Capture page and Collect-now runs, with throttled per-source progress logs. Internally, `tools.commands` becomes a concrete `CommandsConfig` struct (one optional field per capability, same YAML shape; unknown keys now rejected by the parser instead of a hand-maintained validation list).

_By [@x0k](https://github.com/x0k) in [#67](https://github.com/x0k/mem2/pull/67) ([`1ca9a67`](https://github.com/x0k/mem2/commit/1ca9a67))._

#### Mass selection and bulk delete in the web app

Search results and the latest list are now selectable: a checkbox replaces the source-type icon on each card, and the list heading is replaced by a selection toolbar with the selected count, a select-all checkbox, and an Actions dropdown on the right. **Delete selected** (after a confirmation naming the count) calls the new `POST /api/v1/documents/bulk` endpoint's `delete` operation, which deletes many of the caller's documents in one request (at most 1000 ids, duplicates collapsed) and reports `{matched, deleted, missing}` counts — for cleaning up after a bad import, e.g. metadata-only entries captured while subtitle fetching was failing. Select-all is server-side: instead of ids, the same endpoint accepts a `query` selection (the current search query and filters, minus any individually deselected cards) and resolves it server-side rather than only over the loaded cards; the count for the toolbar and confirmation comes from the `total` the search and list responses now both return. Future bulk document operations join this endpoint as new `operation` values rather than new routes. The shared `DocumentCard` gains the optional selection props, `mem2-ui` gains the shared paged list (selection toolbar, paging, bulk-delete task) and confirm dialog, and the collector GUI's search page ports onto them; the Android port follows after review.

_By [@x0k](https://github.com/x0k) in [#68](https://github.com/x0k/mem2/pull/68) ([`f84801e`](https://github.com/x0k/mem2/commit/f84801e))._

### Fixes

#### Declarative collector config for the desktop GUI in Nix

The desktop GUI can now be configured declaratively with the same `config` option as the headless daemon: a NixOS `services.mem2-collect-gui` option and a home-manager module (`homeModules.default`) render `mem2-collect.yaml` from the attribute set — generation shared with the daemon modules via `nix/collector-config.nix` so the front-ends cannot drift — pin it via `MEM2_COLLECT_CONFIG` and launch the GUI with `--read-only-config` and (by default) `--disable-automatic-updates`. `extraPackages` puts external extraction programs on the GUI's PATH for `tools.commands`, and `apiKeyFile` exports an API key file as `MEM2_API_KEY` at launch. The home-manager module additionally provides `services.mem2` and `services.mem2-collect` as systemd user services with their NixOS counterparts' declarative `config` options. Without any module system, the same setup is available by launching the package with the flags (see the desktop docs).

_By [@x0k](https://github.com/x0k) in [#65](https://github.com/x0k/mem2/pull/65) ([`5e300d8`](https://github.com/x0k/mem2/commit/5e300d8))._

## 0.2.2 (2026-12-14)

### Fixes

#### Android design polish: proper logo, bottom search bar, finished app bar

The Android client's launcher icon now uses the real brand letterforms — the bold monospace "m2" glyphs converted from a font to filled vector paths (matching the web favicon), sized inside the adaptive-icon safe zone, with a monochrome layer for themed icons. The in-app TopAppBar shows the brand mark and the current page name on tab screens and the document title with a proper back arrow when reading, replacing the in-content back button; the pre-Android-12 fallback theme now mirrors the shared web palette instead of an unrelated teal, and the window background has a dark variant so cold starts don't flash light. Search moved to a bottom-docked bar (Chrome-style) with leading/clear icons above which mode/source chips sit, and the bottom navigation bar is gone — Capture is a button beside the search field in the same row (with a pending-count badge), Settings moved to the top-app-bar action, and system back returns to Search from Capture/Settings; empty states gained an icon; category chips are honest non-clickable labels instead of tappable-looking no-ops; Dictate/Stop gained mic/stop icons; and the Capture tab icon was redrawn with rounded corners.

_By [@x0k](https://github.com/x0k) in [#63](https://github.com/x0k/mem2/pull/63) ([`3c01782`](https://github.com/x0k/mem2/commit/3c01782))._

#### Revoked API keys are deleted instead of kept as tombstones

Revoking an API key now deletes its row instead of soft-revoking it with a timestamp: the key disappears from the account key list immediately (no permanent "revoked" entries with badges), and the `revoked_at` column is dropped — schema migration 17 on both SQLite and Postgres purges previously soft-revoked rows. Authentication is unchanged in effect (a deleted hash misses the lookup exactly like a revoked one), and the `revoked_at` field is removed from the API key type in the server and the generated clients.

_By [@x0k](https://github.com/x0k) in [#62](https://github.com/x0k/mem2/pull/62) ([`0e31379`](https://github.com/x0k/mem2/commit/0e31379))._

#### Extension options panel heading spacing

The options page panels now have 24px of top padding below the tab bar, so the active panel's heading (Connection/Capture/Backup/About) no longer sits flush against the tab underline.

_By [@x0k](https://github.com/x0k) in [#60](https://github.com/x0k/mem2/pull/60) ([`b875311`](https://github.com/x0k/mem2/commit/b875311))._

#### Launch options to disable updates and lock the config read-only

The desktop GUI accepts `--disable-automatic-updates` (or `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`) to skip the automatic startup GitHub Releases check, for packaged installs managed by the OS package manager — a manual check and download from Settings remains available on request; and `--read-only-config` (or `MEM2_GUI_READ_ONLY_CONFIG=1`) to make the collector config non-editable in the app — the Collect page shows a read-only banner, source/settings/raw-YAML editors and the server URL are disabled, the add-source wizard cannot open, and the backend save commands refuse to write the config file. Collecting, search, file capture and storing the server API key in the OS keyring still work in read-only mode. Both flags follow the existing `--quit-on-close` launch-option pattern and are reported to the frontend through `app_info`.

_By [@x0k](https://github.com/x0k) in [#59](https://github.com/x0k/mem2/pull/59) ([`881b365`](https://github.com/x0k/mem2/commit/881b365))._

#### Optional quit-on-close mode for the desktop GUI

Launching the desktop app with `--quit-on-close` (or `MEM2_GUI_QUIT_ON_CLOSE=1`) makes it run as a plain foreground app: no tray icon is created, `--hidden` autostart launches show the window instead of hiding to the tray, and closing the window drains collector polling and quits the process (like the tray Quit item) instead of hiding to the tray and polling in the background. The default close-to-tray behavior is unchanged.

_By [@x0k](https://github.com/x0k) in [#54](https://github.com/x0k/mem2/pull/54) ([`1ae95c3`](https://github.com/x0k/mem2/commit/1ae95c3))._

#### GUI watch-history captures now fetch captions when yt-dlp is configured

Dropping a YouTube Takeout `watch-history.json` on the desktop app's Capture page (or through `CollectorService::capture_once`) now fetches each video's published subtitles whenever a `fetch_subtitles` tool is configured in the collector settings, instead of always importing title/channel/watch-time metadata only. Without the tool the behavior is unchanged (metadata only, no network calls), and previously captured metadata-only entries under the `capture` source are re-captured with captions because the subtitle-fetch flag feeds their state fingerprint. The Capture page's YouTube Takeout card now says captions are included when the subtitles tool (yt-dlp) is configured.

_By [@x0k](https://github.com/x0k) in [#57](https://github.com/x0k/mem2/pull/57) ([`c38d675`](https://github.com/x0k/mem2/commit/c38d675))._

#### Single `config` option for both NixOS services

Both services in the exported NixOS module now take one declarative `config` option that mirrors each program's native configuration instead of a layer of typed mirror options: `services.mem2-collect.config` is the `mem2-collect.yaml` shape rendered verbatim to YAML (renamed from `settings`, which still works as an alias), and `services.mem2.config` is the server environment as an attribute set of variables (strings, integers or booleans) emitted as `Environment=` entries, with secrets staying in `environmentFile` and `MEM2_ADDR`/`MEM2_DB`/`RUST_LOG` reserved to the structural `address`/`database`/`logLevel` options. The collector additionally gains `extraPackages`, putting declared external programs (yt-dlp, ffmpeg, poppler-utils, tesseract, …) on the service PATH for the `tools.commands` templates in `config`. Defaults are unchanged. Docs for both services updated.

_By [@x0k](https://github.com/x0k) in [#58](https://github.com/x0k/mem2/pull/58) ([`b9e6893`](https://github.com/x0k/mem2/commit/b9e6893))._

#### Nix GUI build now loads the embedded frontend

The Nix `mem2-collect-gui` package now enables Tauri's `custom-protocol` feature (forwarded by a new crate feature in `collector-gui/src-tauri/Cargo.toml` and turned on with `buildFeatures` in the flake). Plain cargo builds previously compiled the app in dev mode, so the webview pointed at the Vite dev server on `http://localhost:1420` and showed a white "Could not connect to localhost: Connection refused" screen outside `tauri dev`. Release bundles produced by `tauri build` are unaffected.

_By [@x0k](https://github.com/x0k) in [#53](https://github.com/x0k/mem2/pull/53) ([`8cfda6f`](https://github.com/x0k/mem2/commit/8cfda6f))._

#### Settle document can now settle at full text

The retention graph's Settle document terminal gains a third destination, `full`: the document keeps its complete text and the review closes with no further review scheduled (the existing `Outcome::Keep` worker path). Previously the only way to express "keep at full indefinitely" in the graph was a Defer node set to the 36,500-day maximum, which still scheduled a far-future review; a model node's `keep` answer also had no honest terminal to land on. The editor's settle destination dropdown and summary gain the Full text option (en/ru), validation and canonical-policy comparison handle the new value, and the OpenAPI `SettleTo` enum (plus generated client types) gains `full`.

_By [@x0k](https://github.com/x0k) in [#64](https://github.com/x0k/mem2/pull/64) ([`934a27c`](https://github.com/x0k/mem2/commit/934a27c))._

## 0.2.1 (2026-12-13)

### Fixes

#### Release pipeline fixes: Docker images and versioned artifact names

The `mem2-collect` full image now extends the lite image's base stage instead of repeating it, so both variants share the same user, certificates and entrypoint definition (the images' contents are unchanged). The lite image also installs `adduser` explicitly now, fixing a build failure that surfaced in the 0.2.0 release, where the slim base had no such tool.

Desktop GUI and Android builds now take their version from the release itself: the Tauri crate, the collector-gui package and Android's `versionName` are bumped by knope with every release, so bundle filenames (for example `mem2-collect_0.2.1_amd64.deb`) and the Android version match the release instead of stale 0.1.x identifiers.

Releases are now published from a draft: the desktop GUI builds attach to the draft in parallel with the other platform payloads, and the release only becomes public once every asset — including the GUI bundles and updater manifest — is attached, so a GUI build failure no longer leaves a partial public release.

_By [@x0k](https://github.com/x0k) in [#50](https://github.com/x0k/mem2/pull/50) ([`43ea361`](https://github.com/x0k/mem2/commit/43ea361))._

## 0.2.0 (2026-12-13)

### Breaking Changes

#### Breaking API split: public `/api/v1/*`, first-party `/api/internal/*`

The flat root route space is gone. The public API now lives under `/api/v1/` (`/api/v1/documents`, `/api/v1/search`, `/api/v1/decide`, `/api/v1/categories`, `/api/v1/me`, and the schema at `/api/v1/openapi.json`), with unchanged explicit-identity semantics: idempotency key, then `external_id`, then body hash — `url` is provenance only there. `/health` stays at the root; it is an ops probe, not API.

Routes only first-party clients call moved to `/api/internal/`: session bootstrap, API-key management, the whole consolidation feature (read included), web-search discovery, and a deriving create route. They stay documented in the same OpenAPI document so first-party clients can generate from one spec, but they carry no version segment of their own — the spec notes they are versioned together with the version in `info.version`, ship in lockstep with the bundled clients, and are not a public contract. Page identity is derived from the shared `urlcanon` crate wherever the client runs: the extension via WASM, the desktop GUI in its Tauri Rust proxy, and Android via a new JNI `liburlcanon.so` — those three post the canonical URL as an explicit `external_id` to the public API. The web app is the one exception: it posts no key to `POST /api/internal/documents`, where the server handler canonicalises and derives `external_id` for prose captures (explicit keys still win, verbatim still requires an explicit key, and uncanonicalisable or over-long URLs fall back to body-hash identity), so the SPA ships no canonicaliser of its own. The collector daemon stays on the public API with its explicit IDs. The unused `POST /admin/requeue` route was removed outright (the store-level requeue primitive remains for tests).

**Upgrade the server and every client together.** There is no compatibility window: old collector, Android, extension and GUI binaries talking to a new server (or a new client talking to an old server) get JSON 404s from the retired root routes.

_By [@x0k](https://github.com/x0k) in [#44](https://github.com/x0k/mem2/pull/44) ([`65b8ed2`](https://github.com/x0k/mem2/commit/65b8ed2))._

### Features

#### Native Android client

A new native Android app (`android/`, Kotlin + Jetpack Compose, minSdk 26 / targetSdk 36) for searching and capturing into your own mem2 server. Search supports hybrid/exact/meaning modes with source-type filters and paging, with the latest memories listed when the query is blank; opening a result shows the saved text and a link to the original page. Capture works by typing, by voice dictation (on-device speech recognition preferred on Android 12+, cloud recognition only as an opt-in setting), from any app's share sheet ("Save to mem2"), and from the text-selection toolbar. Captures made offline wait in an on-device outbox and retry with stable idempotency keys, so a lost response cannot duplicate. The UI is localized in English and Russian, and the API key is stored encrypted with the Android Keystore.

The Nix dev shell now provides the Android toolchain (JDK 21, Gradle, and an `androidenv`-built SDK platform/build-tools 36), and `mk ab` / `mk ad` / `mk ar` build and install debug or signed-release builds. Releases sign the APK in CI from dedicated `MEM2_ANDROID_*` GitHub secrets (separate from the extension CRX key; the `android` job fails the release if they are missing) and attach `mem2-<version>-android.apk` to the GitHub release with checksums. Local release builds without those variables fall back to the debug key for on-device testing only and must never be published.

_By [@x0k](https://github.com/x0k) in [#42](https://github.com/x0k/mem2/pull/42) ([`512ff46`](https://github.com/x0k/mem2/commit/512ff46))._

#### mem2-collect: user-hosted collector daemon

A new `mem2-collect` binary (workspace crate `collector/`) imports local files and external services into mem2 from your own machine — the server still never fetches anything. One YAML config declares sources: watched folders (PDF/EPUB/DOCX/Markdown, Obsidian vaults as folder sources, chat exports, bookmark exports, images, audio and video), maildir and IMAP mail, RSS/podcast feeds, and YouTube history (Takeout exports) plus channel uploads (Data API). Files are scoped only by explicitly defined matching rules (`path_glob`, `filename_glob`, `ext`, mail header/content matchers); documents matching no rule are ignored, and `skip: true` rules exclude matches before extraction.

External integrations are wired through one capability registry (`tools.commands`): the collector asks by task (`extract_pdf_text`, `ocr_pdf`, `transcribe`, `fetch_subtitles`, …) and you supply the command template — nothing is auto-detected. Transcription prefers published subtitles/transcripts, then a configured STT API (with size-based chunking for uploads over 25 MiB), then local Whisper; PDFs go through text extraction, `prepare_pdf` for encrypted/invalid files (per-source `pdf_passwords` glob→password map), and OCRmyPDF/tesseract for scans. State only advances for captures the server accepted, and `--check` validates the config and probes every configured connection.

Deployment: release tarballs now ship `mem2-collect` next to `mem2`, and the collector image is published in two variants — `full` (default `latest`, with poppler/tesseract/ocrmypdf/qpdf/ffmpeg and a pinned yt-dlp) and `lite` (`<version>-lite`, no tool binaries, pure-Rust paths only). A generated JSON Schema for the config (`mem2-collect --print-schema`, committed as `collector/collector.schema.json`) drives editor validation and completion. See the new [collector documentation page](https://x0k.github.io/mem2/collector/).

_By [@x0k](https://github.com/x0k) in [#40](https://github.com/x0k/mem2/pull/40) ([`dbd963d`](https://github.com/x0k/mem2/commit/dbd963d))._

#### Firefox build of the mem2 Capture extension

The extension is now also available for Firefox: releases ship `mem2-extension-<version>-firefox.zip` next to the Chromium package, with the same automatic capture, manual capture, highlights, and YouTube transcripts as on Chromium. Load it via `about:debugging` (**Load Temporary Add-on…**) — a temporary add-on is removed when Firefox restarts, and permanent installs await Mozilla signing.

Requirements changed for Chromium, too: the extension now needs Chrome/ Chromium 148 or newer (current Edge, Brave, and Vivaldi releases qualify), and Firefox 128 or newer. Older browsers will refuse to load it.

_By [@x0k](https://github.com/x0k) in [#38](https://github.com/x0k/mem2/pull/38) ([`afc1bba`](https://github.com/x0k/mem2/commit/afc1bba))._

### Fixes

#### Dependency updates and Nixpkgs 26.11 migration

All dependencies were updated to their latest releases. On the Rust side that includes sqlx 0.9, reqwest 0.13, jsonwebtoken 12, utoipa 6, tower-http 0.7, rusqlite 0.44 and base64 0.23 (the workspace MSRV rises from 1.85 to 1.94 to match, and about fifty nested conditionals collapsed into let-chains as clippy now suggests them). The JavaScript workspace moved to the latest Astro 7.5, Vite 8.4, SvelteKit 3.5.2 and Node 26 types; TypeScript stays on 6.0.3, the last release the lint and type-check tooling can load, since TypeScript 7 has no stable programmatic API for typescript-eslint, svelte-check or Astro's checker yet.

The Nix flake now tracks nixpkgs 26.11 (rustc 1.99.1) instead of 26.05, with the Docker and CI Rust pins raised to match. The OpenAPI document's `info.version` is now `OPENAPI_VERSION` in `server/src/lib.rs` ("1"), decoupled from the crate version so releases no longer rewrite the committed schema. Two latent Nix build issues surfaced and were fixed along the way: the web sandbox source now includes the Paraglide project and messages (its inlang plugins are vendored npm dependencies instead of CDN imports, so the build works offline), and the sandbox check phase gets a CA bundle for reqwest's platform verifier.

_By [@x0k](https://github.com/x0k) in [#41](https://github.com/x0k/mem2/pull/41) ([`8499906`](https://github.com/x0k/mem2/commit/8499906))._

#### Fix web dev sign-in after the API split; search controls polish

The Vite dev server's automatic sign-in still called the retired `/api/me` and `/api/session` routes, so a page load never received a session cookie and the dev app started unauthenticated. It now uses `/api/v1/me` and `/api/internal/session`, and both the sign-in and the dev proxy derive their target from `MEM2_ADDR` in `.env` instead of a hardcoded `127.0.0.1:8799`. The vestigial `/capture` proxy entry was removed (`/capture` is only an SPA page route since the split).

In the web search panel, the Search mode and Web results toggles now flank the search input, their captions show the selected value (with short `Below`/`Two columns` labels; the full sentences remain the accessible names), and the off option uses the power-off icon. Category chips are centered group-by-group like the collector GUI, the clear button is vertically aligned with the filter fields, and clicking the already-selected domain chip on a document card clears the domain filter in both the web app and the collector GUI.

_By [@x0k](https://github.com/x0k) in [#45](https://github.com/x0k/mem2/pull/45) ([`0161489`](https://github.com/x0k/mem2/commit/0161489))._

## 0.1.1 (2026-12-11)

### Features

#### Categorization job, category retention node, and category search filter

A background `categorize` job now labels prose documents with the three fixed questions the decisions proxy can answer in one call: `topic` (technology, science, health, money, culture, other), `durability` (evergreen, ephemeral) and `language`. Labels live in the new `document_category` table (schema v16, which also queues a job for every existing prose document still at `full`), survive every storage tier, and are replaced when a recapture refreshes the body. The vocabulary is owned by the server — this deliberately does not restore the retired per-user taxonomy, whose editable kinds forked labels per account and orphaned stored rows whenever the taxonomy changed.

The labels feed two decisions. The Retention graph gains a `category` node (`categoryKind` + `categoryLabels`, `match`/`else` like the domain and source nodes), and a graph containing one waits while a document's categorize job is still pending instead of branching on missing labels; the labels also ride along in every model node's state. Search and document listing gain a repeatable `?category=kind:label` filter (OR within a kind, AND across kinds), and hits and documents return `categories` for display as chips next to the source and domain.

Categorization is on by default when `OPENAI_API_KEY` is set, tunable with `MEM2_CATEGORIZE`, `MEM2_CATEGORIZE_MAX_CHARS` and `MEM2_CATEGORIZE_TIMEOUT_SECS`, and never blocks capture or search: without a key documents stay uncategorized and a `category` node only ever sees its `else` edge.

_By [@x0k](https://github.com/x0k) in [#30](https://github.com/x0k/mem2/pull/30) ([`84be35f`](https://github.com/x0k/mem2/commit/84be35f))._

#### Discover on the search page

Web discovery moves from its own `/discover` page onto the search page: the separate route and navigation entry are gone, and the search box now drives both lists. A three-state icon toggle (off / below / two columns, persisted in `localStorage`, off by default) controls it — off runs no web search, below lists web results after the memory cards, and two columns puts them beside the cards once a query exists (before that the memory list keeps the full width instead of sitting next to an empty column). Capturing a web result refreshes the memory list so the new document appears immediately; the `POST /discover` API itself is unchanged.

The search mode selector becomes a three-state icon toggle as well (blend / type / sparkles for hybrid / text / semantic), and the whole search block is laid out as labelled rows: the search field (caption, input, help text as the placeholder), then one filters row with the toggles, the source/domain/ date fields and an icon-only clear button. There is no panel title and no filters caption or divider.

`POST /search` (and `GET /search`) responses now carry `counts: {text, semantic, both}` — `total` split by which leg(s) found each hit, counted over the full answer set before paging. The results summary shows the split when more than one kind is present (e.g. hybrid) instead of the redundant mode name, and hit cards show similarity (`both · 87%`) alongside the match kind during search.

_By [@x0k](https://github.com/x0k) in [#33](https://github.com/x0k/mem2/pull/33) ([`a652078`](https://github.com/x0k/mem2/commit/a652078))._

#### Encounter review and consolidation

Capture now records an **encounter** rather than assuming every page is worth archiving forever. A document keeps its full body and is due for review immediately; on the next pass, a consolidation worker asks the user's retention policy whether to keep it. A document is never reduced without a summary, and never moved to a tier that would leave it with no searchable surface; if either is missing the worker retries later.

The policy is a small graph stored per user and edited on a new **Retention** page. Nodes branch on the captured domain, URL path, source type, readability numbers reported at capture, encounter count, or age since the first or last capture, or ask the decision model one closed question (`keep`, `demote`, `unsure`). A `settle` terminal settles at `semantic` (keeping gist, chunks and vectors) or at `stub` (discarding chunks and vectors too); a `defer` keeps the text for another review after a set number of days. There is no separate keep terminal — a long `defer` holds text at `full`. A model node chooses what the model may see: metadata only, metadata plus the gist, or metadata, gist and a capped excerpt. The built-in default holds verbatim captures with a long defer and otherwise runs `entry → age(last capture, 7 days) → demote`, with `else → defer(7 days)` and no model calls: age is the only retention gate, so there is no separate holding period for the server and the graph to disagree about. A row reviewed early keeps its text. A model failure or unavailable model keeps the text without following the `unsure` edge; only a genuine `unsure` answer follows it, and an unwired `unsure` keeps the text. Reset returns to the default; the graph is available at `GET`/`PUT`/`DELETE /consolidation`.

Re-encounters are counted: `seen_count` and `last_seen_at` are updated by a duplicate capture or an in-place refresh, and every capture marks the row due again, so a page still in use is not downscaled mid-use. The count is not the default retention signal — the graph ignores it unless a `visits` node opts in — and there is no client-reported attention API.

Consolidation is on by default and can be tuned with `MEM2_CONSOLIDATION`, `MEM2_CONSOLIDATE_INTERVAL_SECS` and `MEM2_CONSOLIDATE_RETRY_SECS`.

The extension groups repeated visits to the same page into one encounter bucket: visits closer together than **New encounter after** capture once, and every visit inside the bucket refreshes it so an open or frequently reloaded page stays in the same encounter.

This release removes the features that competed with that model: tagging and the per-user taxonomy, the previous automatic age-based retention rules, the `archived` tier and its manual tier-change route. The ladder is now `full -> semantic -> stub`, moved only by consolidation; deletion remains the explicit control. `MEM2_TAGGING`, `MEM2_TAG_*`, `MEM2_TOPICS` and `MEM2_RETENTION_INTERVAL_SECS` are gone.

Schema v10 adds `document.seen_count`, `document.last_seen_at` and `document.consolidate_after` (and the `document_event` table). Existing documents start with `seen_count = 1`, `last_seen_at = captured_at` and no pending review, so no existing memory is consolidated until it is captured again. Schema v11 restores former `archived` rows to `full` and drops the tag and retention tables and columns. Schema v12 removes the unused `document_event` table, v13 adds `consolidation_policy`, and v14 stores the capture-time readability numbers (`quality_root`, `quality_chars`, `quality_link_density`, `quality_paragraphs`) that extension captures now send with each page; captures without them read as not readable in the graph. Schema v15 gives every user a stored `consolidation_policy` row seeded with the default graph (resetting writes the default back instead of deleting the row), so the API no longer needs a `custom` flag to say where a graph came from.

_By [@x0k](https://github.com/x0k) in [#27](https://github.com/x0k/mem2/pull/27) ([`29a2b98`](https://github.com/x0k/mem2/commit/29a2b98))._

#### English/Russian language setting in the web app and the extension

Both UIs gain an EN/RU language switch next to the theme control (web app header, extension popup header and options header), remembered per browser profile and detected from the browser's preferred language on first use. The web app uses Paraglide JS v3 (ICU message format) with a stored-preference strategy — the SPA is client-rendered inside the Rust binary, so there are no localized URLs: switching persists the choice (`localStorage`, mirrored to a cookie) and reloads the same page in the new language. The extension compiles its own Paraglide catalog for the popup and options pages and switches in place: the locale lives in `chrome.storage.local` (deliberately outside the synced settings backup, like the theme), and an overwritten `getLocale()` reading the shared `localeManager` state re-renders every message without a reload.

The shared `mem2-ui` package carries a `localeManager` next to the theme manager plus a `LanguageToggle`, and a `SegmentedControl` base component (bindable value, radiogroup keyboard support) that now backs the theme/language toggles, the web search filter groups, and the popup's per-site Allow/Block rules; the few strings the shared components render themselves (theme names, dismiss, loading) come from a small dictionary there, and the page-injected highlighter toolbar receives its localized strings from the worker as injection arguments. Catalogs live in `web/messages/` (342 messages) and `extension/messages/` (290 messages); `compile:i18n` regenerates the git-ignored output before typecheck/test, and `check:i18n` (inlang check) runs as part of both packages' `verify`.

Strings composed outside the page bundles — the extension worker's diagnostic reasons/errors and server API messages — remain English; everything the pages render around them is localized.

_By [@x0k](https://github.com/x0k) in [#35](https://github.com/x0k/mem2/pull/35) ([`1eb2e9f`](https://github.com/x0k/mem2/commit/1eb2e9f))._

#### Light theme with a System/Light/Dark switch

The web app and the browser extension (popup and options pages) gain a light theme alongside the existing dark one, selectable from a new System / Light / Dark segmented control in the app header, the extension popup header and the options header. "System" — the default — follows the operating system's `prefers-color-scheme` setting live; an explicit Light or Dark choice overrides it and is remembered per browser profile (`localStorage` on the web, `chrome.storage.local` in the extension, deliberately outside the synced settings backup).

The shared `mem2-ui` package carries the feature: `tokens.css` grew a light palette reached through a `data-theme` attribute plus the media query, a reactive `themeManager` (`theme.svelte.ts`) owns the preference and derives the resolved theme from the OS via Svelte's `MediaQuery`, and `ThemeToggle` renders the control. Each app injects only its persistence adapter. The choice is stamped before first paint (a blocking inline script in the web shell; the extension entries load it before mounting), and the two graph editors, node accents, the highlighter toolbar and the server's placeholder page were tokenised so nothing stays hard-coded to the dark palette.

_By [@x0k](https://github.com/x0k) in [#34](https://github.com/x0k/mem2/pull/34) ([`9ed9f54`](https://github.com/x0k/mem2/commit/9ed9f54))._

#### OpenAPI schema, and the retention node as a tagged union

`GET /openapi.json` now serves an OpenAPI 3 document generated from the router and its DTOs (committed as `server/openapi.json`, with a test that fails when the two drift; regenerate with `cargo run -q -p mem2 --bin openapi > server/openapi.json`). It covers every route with request/response shapes, the uniform error body, and the three auth modes plus the session CSRF header as security schemes. The web UI's and the browser extension's clients are generated from it with Hey API (`pnpm --filter mem2-web run generate:api`, `pnpm --filter mem2-extension run generate:api`), replacing the hand-maintained wire mirrors and raw `fetch` call sites. Each client keeps its own transport semantics (session CSRF injection and one rotated-token retry in the web UI; per-settings server URL and bearer key, and degrade-on-failure, in the extension).

The retention graph's `Node` is remodelled from one flat struct into a tagged union on `kind`: each variant (in Rust and in the editor's `PolicyNode`) carries only the fields its condition reads, which is also how the OpenAPI schema and a retried save now serialise it. Stored graphs in the former flat format still parse — undeclared fields are ignored — and are rewritten in the tagged form on the next save; `version` stays 1.

Two wire tightenings ride along: `POST /documents` now rejects an unknown `processing` value at parse time (still a 400) instead of after validation, and `/decide`'s `decision` is a closed `keep|skip|unsure` enum in the schema (the JSON values are unchanged).

_By [@x0k](https://github.com/x0k) in [#36](https://github.com/x0k/mem2/pull/36) ([`9bc1e6f`](https://github.com/x0k/mem2/commit/9bc1e6f))._

#### Related documents on the document page

`GET /documents/{id}/related` returns the caller's documents closest to the given one by chunk embedding, closest first (`limit` default 5, max 20). The queries are the document's own stored chunk vectors — no embedding-endpoint call — grouped by document and scored by the closest chunk pair, kept only within cosine distance 0.7. Long documents contribute at most 16 evenly spaced chunk vectors as queries. A document with no embedded chunks (`verbatim`, `stub`, or still waiting for the embedding worker) answers with an empty list; a `semantic`-tier document still relates through its surviving vectors.

The document page shows the result as a "Related memories" section using the search result card, now extracted from `PagedList` as the shared `MemoryCard` component (filter chips stay interactive only where callbacks are passed; related cards show a similarity badge instead of the search matched-kind pill).

Semantic-only search hits and related hits now carry the matching chunk's full text as their snippet instead of a 320-character preview with a trailing marker; display shortening is the client's job (`line-clamp` in the card, whose snippet mapping also collapses paragraph whitespace so previews cannot render a blank line and a lone ellipsis).

The stub-tier copy no longer claims a gist always remains: a document settled to `stub` before its summary job ran has none, and the page now says so. Tier pills are neutral-styled (no warn/err color encoding by variant), and the source-type and tier pills carry uniform category icons.

_By [@x0k](https://github.com/x0k) in [#31](https://github.com/x0k/mem2/pull/31) ([`ce6aa38`](https://github.com/x0k/mem2/commit/ce6aa38))._

#### Remove document node in the retention graph

The Retention graph gains a `remove` terminal node — **Remove document** in the editor's Outcomes group — beside `settle` and `defer`. Wiring a branch to it deletes the matched document entirely: the row itself, its body, chunks, vectors and gist, through the same delete path as an explicit `DELETE /documents/{id}`. It is the stronger sibling of a `stub` settle (which keeps title, URL and gist): where the stub forgets the text but remembers the source, `remove` forgets the source too — for example, ephemeral-category captures past an age gate, or a domain the archive no longer wants at all.

Removal is the explicit forget, so unlike a settle it is not gated on the gist/vector safety rules: a document with no summary yet or incomplete embeddings is still removed, because nothing is left for a missing gist to make invisible. The delete is seq-guarded against the worker's claimed snapshot (like a tier move), so a re-capture between claim and decision is never deleted on stale evidence. Chunkless verbatim captures never reach the graph — internal payloads such as the extension's synced settings stay exactly as captured — so they cannot be removed this way; delete those explicitly. The server validates and evaluates the new kind (`remove`, a terminal with no outputs) and the editor mirrors it, including a permanent-and-irreversible warning in the node inspector.

_By [@x0k](https://github.com/x0k) in [#32](https://github.com/x0k/mem2/pull/32) ([`facebb0`](https://github.com/x0k/mem2/commit/facebb0))._

#### Reset deferred reviews from the Danger zone

The Account page's Danger zone gains a "Reset deferred reviews" action next to "Delete all memories". It calls the new session-only `POST /consolidation/reset-reviews`, which sets every deferred document's `consolidate_after` deadline to now, so the consolidation worker reviews them on its next pass instead of waiting out a long defer. Documents that have already settled are not pulled back into the review queue, and the response reports how many reviews were reset.

_By [@x0k](https://github.com/x0k) in [#29](https://github.com/x0k/mem2/pull/29) ([`8a901d7`](https://github.com/x0k/mem2/commit/8a901d7))._

#### Shared UI components for web and extension

The web UI and the browser extension now share one component library, the new `mem2-ui` workspace package in `ui/`. It holds the design tokens and the components both surfaces need — `Button`, `Badge`, `Alert`, `Panel`, `PanelHead`, `Field`, `Switch`, `Spinner`, `IconButton`, `Toast` and the graph-editor node card (`FlowNode`) — styled with Tailwind utilities over a single shared palette, and packaged with `@sveltejs/package` so each app imports generated types from `dist/`.

Both graph editors (the extension capture pipeline and the web retention policy) now render their nodes through the same `FlowNode` card, differing only in node kinds, labels and accent colours. The extension's options page and popup were rebuilt on the shared buttons, fields, switches and alerts, replacing their duplicated local styles, and the web app's local primitive components were deleted in favour of the shared ones. The extension build gains Tailwind for its pages so the shared components render identically in both places.

_By [@x0k](https://github.com/x0k) in [#29](https://github.com/x0k/mem2/pull/29) ([`8a901d7`](https://github.com/x0k/mem2/commit/8a901d7))._

### Fixes

#### Documentation rewritten for end users

The docs site is rebuilt around using mem2 — getting started, capturing, searching, retention, settings and API keys, scripts, backup and upgrades, troubleshooting, and a changelog page rendered from `CHANGELOG.md` — replacing the developer-oriented architecture, API, benchmark, configuration, deployment, development, and releases pages. The site logo now appears in the header and splash hero, internal links use the constant `/mem2` base in dev and production, and the `starlight-links-validator` and `starlight-llms-txt` plugins validate links and publish `llms.txt` files. The root and browser extension READMEs are shortened to match.

_By [@x0k](https://github.com/x0k) in [#37](https://github.com/x0k/mem2/pull/37) ([`f6b8f19`](https://github.com/x0k/mem2/commit/f6b8f19))._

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
