---
title: Desktop app
description: Search and capture in a native window, and collect folders, mail and feeds automatically from the same app.
---

The desktop app (**mem2-collect**, for Windows, macOS and Linux) is a
native window that combines the mem2 client with the collector. Search
and capture work right in the app, and the **Collect** page adds
folders, mail and feeds as collecting sources through a wizard — the
same collector the headless `mem2-collect` daemon runs, without editing
YAML. The collector library is embedded in the app: there is no sidecar
binary to run and no extra port to open. One connection serves both
halves. For what sources, rules and tools mean, see
[Files, mail and feeds](/collector/).

## Install and connect

1. Download the desktop bundle for your platform from
   [GitHub Releases](https://github.com/x0k/mem2/releases) — a Windows
   installer, a macOS app, or a Linux `.deb` / AppImage. The bundles are
   currently **unsigned**, so Windows SmartScreen or macOS Gatekeeper may
   warn about an unknown publisher on first install.
2. In the web app, create an API key for the desktop (**Settings → API
   keys**, shown once — see [Settings](/settings/)).
3. On first launch, a connection dialog blocks the rest of the UI until
   you save: enter the server address (prefilled with
   `http://127.0.0.1:8799` for a server on the same computer) and the API
   key, optionally **Test the connection**, then **Connect**. A passing
   test is not required to continue — you can fix a wrong address later
   in **Settings** (the gear button). After connecting, the app opens
   the **Add a source** wizard on the Collect page.

The API key is stored in your OS keyring on this device only, never in
the config file, and takes effect on the next check or run — no restart
needed. The server must be reachable from this computer; for a remote
server use an HTTPS address (see
[Getting started](/getting-started/)). On Windows, the installer uses
WebView2, which ships with Windows 11 and recent Windows 10.

## Search

The landing page is the client itself. The search box offers the same
three modes as the web app — **Best match** (hybrid), **Exact words**,
and **By meaning** — plus filters by type, domain, captured dates, and
the automatic category chips (clicking a chip on a result applies it as
a filter). With an empty query it lists your latest memories instead.
With an AI provider configured, the **Web results** toggle beside the
search modes also searches the web (below the cards or in two columns),
and capturing a web result saves it like any other memory. `Ctrl+K`
(`⌘K` on macOS) focuses search from anywhere in the app. See
[Searching](/searching/) for how the modes differ.

Opening a result shows the saved text (or summary), word and embedding
counts, related memories, and a delete button; **Open original** follows
the source link when there is one. For a memory collected from a local
file, an **Open file** button opens the original file in its default
app.

## Capture

The **Capture** page has two tabs:

- **Text** — paste or type a note with an optional title, URL, kind and
  external ID.
- **File** — drop a file or folder anywhere in the window (the app jumps
  to Capture with it loaded), or browse for one. **Preview** shows what
  would be captured without saving anything. YouTube Takeout exports
  are detected and parsed as watch history; when a `fetch_subtitles`
  tool (yt-dlp) is configured under **Collect → Settings**, each
  video's published captions are fetched and included, otherwise the
  import is metadata only (title, channel, watched time). The format
  cards under the drop area show what is built in and what needs a
  tool configured;
  a **Set up** button there jumps straight to the matching command in
  the collector settings.

File imports need the collector's extraction tools (OCR, Whisper,
ffmpeg) for images, audio, video and scanned PDFs — configure them
under **Collect → Settings**; see
[Files, mail and feeds](/collector/) for how the tool commands work.
While automatic collecting is running, file imports are refused with a
"collector is busy" message — pause collecting first. Text capture goes
straight to the server and works regardless. Imports run in the
background: the queue, per-file results and a live log tail stay on
the Capture page even if you navigate away and back, and **Cancel
import** stops the run after the item currently in flight (completed
items stay captured; the rest retry next time). The same cancel works
for a Collect page “Collect now” run from its Cancel button. The format
cards carry the controls that apply to them: the YouTube Takeout card
has a subtitle segmented control — off (metadata only), fetch with
skip-and-retry on failure, or fetch keeping a metadata-only entry on
failure — plus the preferred subtitle languages, with explanations
behind help icons; the Scanned PDFs card has the OCR
mode selector and the Audio card the transcription language — the
same fields as **Collect → Settings**, shown disabled when the
config is externally managed. See
[Files, mail and feeds](/collector/) for the
`on_transcript_error` policy and `tools.subtitle_languages`.

## Collect

The **Collect** page has three tabs:

- **Sources** — add, edit and remove sources, and start or pause
  automatic collecting.
- **Settings** — the default check interval and the extraction tools
  (OCR, speech-to-text, program commands), as a form or as raw YAML.
- **Logs** — the collector's live output, filterable by text.

### Sources

The panel at the top shows whether collecting is running. **Collect
now** runs every source once; **Preview** is a dry run that saves
nothing; **Pause collecting** / **Turn on automatic collecting** start
and stop polling. Opening the app does not start polling by itself —
turn it on here, in the wizard, or from the tray menu. If you have
unsaved edits, collecting waits until you save or discard them, since
it always runs on the saved configuration.

**Add a source** opens a three-step wizard (Source → Details → Done):

- **Folder of files** — documents and media from a folder on this
  machine, with format tiles (notes & text, documents, images, audio,
  video) that become matching rules. Tiles needing an external tool
  stay disabled until that tool is configured in Settings.
- **Obsidian vault / notes** — a folder preset for `*.md` /
  `*.markdown` files saved as notes.
- **Mail folder** — a maildir tree or folder of `.eml` files.
- **News feed or podcast** — an RSS/Atom feed URL or a local feed file,
  optionally fetching full article pages and transcribing episodes.
- **Email inbox on a server** — an IMAP mailbox polled by UID.
- **YouTube channel** — new videos from a channel via the YouTube Data
  API, optionally fetching published subtitles.

Each step presets a sensible check interval (you can pick a preset or a
custom one, minimum 5 seconds) and hides advanced toggles under
**Advanced settings**. The last step summarizes the source and offers
**Check connection**; a failed check warns but does not block saving.
Finish with **Save and start collecting** or **Save only**. A YouTube
Takeout history export is not a wizard source — import it once through
**Capture → File**.

Existing sources are cards showing the kind and location, how many
items were collected, the newest item, the last run's result, and the
next check countdown while polling. Expand a card to edit its name,
path (with a folder picker), interval and per-type fields, or remove
it. **More options** holds the matching rules, locked-PDF passwords,
and per-type switches. A problem such as a moved folder is shown on
the card itself.

### Settings

Settings holds the default check interval (for sources without their
own), the OCR mode, the optional speech-to-text API, and the program
commands — one command template per capability, with a **Use example**
button each, and nothing auto-detected (see
[Files, mail and feeds](/collector/) for the templates). Plain text and
documents with a text layer need none of this; the commands only come
into play for scanned PDFs, images, audio and video.

The tab has two views. **Form** edits the settings above, plus the
sources themselves. **Raw config** shows the whole `mem2-collect.yaml`
in an editor with YAML syntax checking and a searchable config
reference; it saves the file verbatim, comments included, while form
saves rewrite the file and drop comments.

### Logs

Logs streams everything the collector prints while it runs, newest at
the bottom; the search box filters lines by text, and **Clear** empties
what is shown (the lines are not saved to disk). When a source fails —
a moved folder, a rejected sign-in — the error appears both on the
source card and here, with the source named in the line.

## Window, tray and updates

Closing the window hides it to the tray and collecting continues in the
background; quit from the tray menu (**Quit**). The tray menu also has
an **Open mem2** item, a Start/Stop polling toggle whose label follows
whether polling is actually running, and left-clicking the tray icon
shows the window. Launching the app again while it is running just
shows the existing window.

The gear **Settings** dialog holds the shared connection (server URL
and API key, with **Test connection**), theme (System follows your OS;
Light or Dark pins it), interface language (English or Russian, applied
immediately), and app updates. Polling controls live on the Collect
page only, not here. A **Start collecting when I log in** toggle on the
Collect page opens the app hidden in the tray at sign-in.

At startup the app checks GitHub Releases for a newer version; when one
is available, Settings shows a banner with **Download and restart**.
The updater verifies its bundles separately from OS code signing — the
bundles themselves remain unsigned (above). Packaged or managed installs
can launch with `--disable-automatic-updates` (or `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`) to
skip the automatic startup check — updates then normally arrive
through the package manager, though Settings still offers a manual
check and download on request. Similarly, `--read-only-config` (or
`MEM2_GUI_READ_ONLY_CONFIG=1`) locks the collector config for
externally managed setups (for example one generated by the NixOS
module): the Collect page shows a read-only banner, every config
editor (sources, settings form and raw YAML, server URL) is disabled
and the backend refuses config saves. Collecting, searching and
capturing still work, as does storing the server API key in the OS
keyring.

## Config file and secrets (for switching to headless)

Forms and wizard aside, the app drives the same `mem2-collect.yaml` as
the headless daemon (`$MEM2_COLLECT_CONFIG` if set, else
`./mem2-collect.yaml` in the working directory if present, else
`~/.config/mem2-collect/mem2-collect.yaml`, or
`%APPDATA%\mem2-collect\` on Windows) — so a config you built here runs
under the daemon and vice versa.

Two secret rules are worth knowing. The server API key is stored in
your OS keyring, never in the config file (typing a key in Settings
moves it there; a literal token found in the file triggers a warning).
Other secrets — mailbox passwords, YouTube and speech-to-text keys —
are referenced by environment-variable *name*, and the app only sees
variables present when it was launched.

### Declarative config with Nix

On NixOS or with home-manager the collector config can be managed
declaratively instead of through the GUI, with the same `config`
attribute set the headless daemon service takes. The flake's
home-manager module deploys the generated `mem2-collect.yaml` to
`~/.config/mem2-collect/` and launches the GUI pinned to it with
`--read-only-config` (plus `--disable-automatic-updates`, the right
default for a Nix-managed install):

```nix
imports = [ inputs.mem2.homeModules.default ];

services.mem2-collect-gui = {
  enable = true;
  quitOnClose = true; # optional: no tray, closing the window quits
  apiKeyFile = "/run/agenix/mem2-api-key"; # exported as MEM2_API_KEY at launch
  extraPackages = [ pkgs.yt-dlp pkgs.ffmpeg ]; # for tools.commands templates
  config = {
    server.url = "https://mem2.example.com";
    server.token_env = "MEM2_API_KEY";
    sources = [
      {
        name = "inbox";
        type = "folder";
        path = "/home/you/inbox";
        rules = [ { path_glob = "*"; } ];
      }
    ];
  };
};
```

With `config` (or `configFile`) set, the Collect page shows the
read-only banner and every config editor is disabled — change
sources, tools or the server URL in the Nix expression and rebuild.
The collector state file defaults to next to the deployed config.
Without either option no config is deployed and the first-launch
dialog works as usual.

On NixOS without home-manager, `services.mem2-collect-gui` in the
flake's NixOS module is the same option set writing the same
wrapper into `environment.systemPackages`, with the state file
defaulting to `~/.local/state/mem2-collect/` for the invoking user.
`homeModules.default` also provides `services.mem2` and
`services.mem2-collect` as systemd *user* services — the server and
the headless daemon with the same declarative `config` options as
their NixOS counterparts. Do not run the daemon and the GUI's
embedded collector against the same config: they are alternatives.

Without any module system, the launch flags do the same job by
hand: write the YAML wherever you like, then launch with
`mem2-collect-gui --read-only-config --disable-automatic-updates`
(`MEM2_COLLECT_CONFIG` selects the file, `MEM2_API_KEY` the key;
copy the desktop entry to `~/.local/share/applications/` and add
the flags to its `Exec=` line to bake them into launches).

## Headless instead?

The `mem2-collect` daemon is unchanged and remains the way to run the
collector on a server or in Docker, where there is no window to open.
See [Running it as a service](/collector/) for the systemd and Docker
shapes. The desktop app is for the machine where your files and mail
already are.

## Building from source

See [`collector-gui/README.md`](https://github.com/x0k/mem2/tree/main/collector-gui)
for development and signing notes. To build a bundle locally:

```sh
pnpm install
pnpm --filter mem2-collector-gui run tauri build
```

This needs the platform toolchain (MSVC build tools on Windows; on
Linux the repo's Nix shell carries GTK 3 / WebKitGTK 4.1 / libsoup 3
for Tauri's webview).

## Troubleshooting

- **Blank window on Linux** with `Failed to create GBM buffer` in the
  terminal: WebKitGTK's DMABUF renderer is broken on some
  GPU/driver combinations. Launch with
  `WEBKIT_DISABLE_DMABUF_RENDERER=1` for that machine.
- **"Collector is busy"** when collecting or importing a file:
  automatic collecting (or a run in progress) holds the collector.
  Pause collecting first; the refused action does not queue.
- **A folder collects nothing:** a folder source imports only what its
  matching rules select. The wizard presets a rule; if you removed it,
  add one back (“import everything” is a catch-all path rule) — see
  [Files, mail and feeds](/collector/).
- **The connection dialog will not go away / checks fail:** until
  connection setup is saved, run/check/start are refused everywhere,
  including the tray. Recheck the server address (base URL only) and
  key with **Test connection** in the gear Settings.
- **Unsaved changes block collecting:** save or discard form edits
  first — collecting always runs on the saved configuration.
