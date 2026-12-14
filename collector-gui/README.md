# mem2 desktop client

Desktop (Tauri v2 + SvelteKit) mem2 client. The landing page is the
client itself: search memories (hybrid/text/semantic, filters by
source type, domain, dates and categories), browse the latest
captures, open a document (with related memories and delete), and
capture — paste text, or drop/pick a file or folder (YouTube Takeout
exports are detected and parsed as such; dropping files anywhere in
the window opens Capture with them loaded). The collector keeps its
own page (`/collector`, tabs for status, sources, adding a source,
logs and the raw config): edit the collector config in forms instead
of YAML, probe connections (**Check**), run sources once (optionally
dry-run), and watch live logs. Polling keeps running from the tray
when the window is closed. Shared connection settings live in the
Settings dialog (top-bar gear); polling controls live on the Collect
page only. `Ctrl/Cmd+K` focuses search from anywhere.

Client API calls (search, documents, capture) are proxied by the Rust
side (`client_*` commands in `src-tauri/src/lib.rs`): the bearer token
is resolved from the collector config in-process and never reaches
JavaScript. The Rust side also embeds the `mem2-collect` library
behind `CollectorService` (`collector/src/service.rs`) — no sidecar
binary and no listening HTTP port. The CLI daemon (`mem2-collect`) is
unchanged and remains the headless way to run the collector.

## Develop

Inside the repo dev shell (`nix develop`, or direnv's `use flake` —
the shell carries GTK 3 / WebKitGTK 4.1 / libsoup 3 for Tauri's Linux
webview):

```sh
pnpm install
mk gd   # tauri dev — Vite on port 1420 + native window
mk gds  # gd + mem2 backend, with the dev connection pre-set (below)
mk g    # frontend check + build, then cargo check -p mem2-collect-gui
mk gb   # cargo build -p mem2-collect-gui (debug binary)
```

`mk gds` starts the mem2 server (`cargo run --bin mem2`, reading the
repo `.env`), exports `MEM2_API_KEY` from `.env`'s `MEM2_TOKEN` for
the GUI process, and points the GUI at a project-local dev config —
`$MEM2_COLLECT_CONFIG` defaults to `data/mem2-collect.yaml` in the
repo (gitignored; created with the local server URL if missing) — so
your real `~/.config/mem2-collect/` config is never touched by dev
runs. It waits for the server's `/health` before launching Tauri, and
stopping the session stops the backend too.

Without `mk`, the equivalents are
`pnpm --filter mem2-collector-gui exec tauri dev` and
`pnpm --filter mem2-collector-gui run tauri dev`. The Svelte
frontend also runs standalone in a browser with mock IPC
(`pnpm --filter mem2-collector-gui run dev:browser`,
<http://localhost:1420>), which is handy for UI work without compiling
Rust; the mock backend is substituted by a Vite alias at bundle time
and never ships in production builds.

On Windows you need the MSVC build tools; WebView2 ships with
Windows 11 and recent Windows 10.

App icons in `src-tauri/icons/` are rasterized from the shared
`web/static/favicon.svg` (`rsvg-convert` at 32/128/256px, the 256px
PNG embedded in `icon.ico`); `static/favicon.svg` here is a copy of
the same file for the webview.

## Build

```sh
pnpm --filter mem2-collector-gui run tauri build
```

This produces the platform bundle (NSIS/MSI exe on Windows, `.deb` /
AppImage bundles on Linux, `.app` on macOS unsigned).

### Code signing

Bundles are currently **unsigned**. The release workflow's `gui` job
(`.github/workflows/release.yml`) builds them with `tauri-action` on
Windows, macOS (universal) and Linux and attaches them — with updater
signatures and `latest.json` — to the GitHub release. To ship signed
builds:

- **Windows:** Authenticode via `bundle.windows.certificateThumbprint`
  (OV/EV certificate in the CI runner) or a custom `signCommand`;
  without it, SmartScreen shows an "unknown publisher" warning.
  Azure Trusted Signing is the cheaper hosted alternative.
- **macOS:** Developer ID Application certificate + notarization
  (`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`,
  `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`,
  `APPLE_TEAM_ID` secrets for `tauri-action`); without it, Gatekeeper
  blocks the app. `icon.icns` was generated from the 256px PNG —
  regenerate from a 1024px master for crisp icons.
- **Linux:** no signing convention for deb/rpm/AppImage.

Updater signing is separate from OS code signing: the in-app updater
(`tauri-plugin-updater`, endpoint
`https://github.com/x0k/mem2/releases/latest/download/latest.json`)
verifies update bundles against the minisign public key embedded in
`tauri.conf.json`. The matching private key lives only in the
`TAURI_SIGNING_PRIVATE_KEY` GitHub secret (empty password), which the
release workflow's `gui` job uses via `tauri-action` to sign updater
artifacts and generate `latest.json`. Lose that key and already-
installed apps will reject future updates — back it up somewhere
outside the repo; rotating it means installed apps stop updating
until they get a build with the new public key.

## Config and secrets

The GUI uses the canonical config path from
`CollectorService::default_config_path()`:
`$MEM2_COLLECT_CONFIG`, else `./mem2-collect.yaml` if present, else
`%APPDATA%\mem2-collect\mem2-collect.yaml` on Windows
(`~/.config/mem2-collect/mem2-collect.yaml` elsewhere).

On first launch — no config file at that path yet, or a config whose
server URL is blank — the app shows a blocking connection-setup dialog
(server URL + API key, prefilled with `http://127.0.0.1:8799`) and the
rest of the UI stays
inaccessible until the settings are saved there; only then is the
config file created. The dialog can test the connection before
continuing, but a passing check is not required to proceed.

Secrets follow the collector's existing model with one GUI addition:
the server API key typed into Settings or the setup wizard is stored
in the OS keyring (`mem2-collect` / `server-api-key`), never in the
config file, and takes effect on the next check/run with no restart.
Loads resolve `token_env`/literal first, then the keyring entry, then
`MEM2_API_KEY`/`MEM2_TOKEN`. Other secrets still follow the env-name
model (`password_env`, `api_key_env` fields name the variable, never
hold the value). Resolved secrets are stripped before anything is
written back to YAML. Literal tokens/passwords already in the file
are masked in the form (blank = keep) and round-trip only between the
file and the Rust side. `pdf_passwords` values are likewise masked in
the form view. The raw YAML tab edits the file verbatim (comments
preserved) — it is your file, on your machine, shown in your own app.

The GUI process inherits the launch environment, so a `token_env` /
`MEM2_API_KEY` fallback only sees variables set before the app
started, e.g. from the shell you launch it from, or via Windows user
environment variables. A key typed into the GUI needs no such setup.

## Troubleshooting

Blank window with `Failed to create GBM buffer` messages: WebKitGTK’s
DMABUF renderer is broken on some GPU/driver combinations. This is
machine-specific, so nothing sets it by default — opt in per machine:

```sh
WEBKIT_DISABLE_DMABUF_RENDERER=1 mk gd
```

## Behaviour notes

- Until connection setup is completed (above), run/check/start —
  including from the tray menu — are refused; the dialog is the only
  way into the app.
- Closing the window hides it to the tray; polling continues. Quit
  from the tray menu. The tray menu also has a Start/Stop polling
  toggle whose label follows whether polling is actually running.
  `--quit-on-close` runs the app as a plain foreground app instead:
  no tray icon is created, `--hidden` is ignored, and closing the
  window drains polling and quits (like the tray Quit item) rather
  than hiding to the tray. `MEM2_GUI_QUIT_ON_CLOSE=1` is accepted as
  a fallback for launchers that cannot pass args.
- `--disable-automatic-updates` (or
  `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`) skips the
  automatic startup update check, for packaged installs managed by
  the OS package manager. A manual check/download from Settings
  remains available.
- `--read-only-config` (or `MEM2_GUI_READ_ONLY_CONFIG=1`) makes the
  collector config non-editable in the app (Collect page banner;
  sources/settings editors and the server URL disabled; backend
  refuses config saves), for externally managed configs such as ones
  generated by the NixOS module. Collecting/search/capture and the
  keyring API key still work. The flake's NixOS and home-manager
  `services.mem2-collect-gui` modules generate the config from their
  declarative `config` option and pass this flag for you.
- Start-at-logon is the optional `Autostart` toggle in the header.
- **Run once** / **Import** while the daemon is polling are refused
  rather than racing the daemon's state file.
- Form saves rewrite the YAML through the config serializer: comments
  and key order are not preserved on that path (use the raw YAML tab
  when they matter), and `~/…` paths come back absolute.
