# mem2

A private, searchable second memory for the pages you read and the videos
you watch. Run it on your own machine: one small program, one database file,
no account with anyone else.

Capture into it from wherever you are: the browser extension saves
worth-keeping pages and video transcripts automatically as you browse —
no clipping by hand — the Android app takes shares, notes and voice
notes, and the desktop app searches your archive and collects folders,
mail and feeds from your computer. Scripts or the web app's Capture page
can also save things manually. mem2 never fetches pages itself, so what
you saved stays searchable even after the original page changes or
disappears. Search finds things by exact words, by meaning, or both.

## Quick start

You need a Docker installation, or [Nix](https://nixos.org/download/):

```sh
# Docker (first generate a sign-in token and keep it):
openssl rand -hex 16
docker run -d --name mem2 \
  -p 127.0.0.1:8799:8799 \
  -v mem2-data:/data \
  -e MEM2_TOKEN=<paste-the-token-here> \
  -e MEM2_ADDR=0.0.0.0:8799 \
  -e MEM2_DB=/data/mem2.db \
  ghcr.io/x0k/mem2:latest

# …or from a checkout, with Nix:
nix build path:.#default
cp .env.example .env        # set MEM2_TOKEN (and optionally OPENAI_API_KEY)
./result/bin/mem2
```

Then open <http://127.0.0.1:8799>, sign in with your token, and save
something with the **Capture** page. Setting `OPENAI_API_KEY` additionally
enables meaning-based search, summaries, and web results; without it,
capture and exact-word search still work entirely locally.

## Clients

Builds of all clients are in the
[GitHub releases](https://github.com/x0k/mem2/releases). Each connects to
your server with an API key created under **Settings → API keys** in the
web app (see [Settings & API keys](https://x0k.github.io/mem2/settings/)).

- **Browser extension** — the **mem2 Capture** extension (Chromium and
  Firefox, built from one source tree) saves pages automatically as you
  read, or on demand from its popup, the right-click menu, or a keyboard
  shortcut — including YouTube transcripts and passages you highlight.
  See [Capturing pages](https://x0k.github.io/mem2/capturing/).
- **Android app** (Android 8+) — search your memories and capture by
  typing or dictating, or share text and links to it from any app; offline
  captures queue and send when the server is reachable again. See
  [Android app](https://x0k.github.io/mem2/android/).
- **Desktop app** (Windows, macOS, Linux) — a native window combining the
  mem2 client with the collector: search and capture in the app, and
  collect folders, Obsidian vaults, mail, feeds and YouTube channels
  automatically, with polling continued from the tray when the window is
  closed. It shares its `mem2-collect.yaml` config with the headless
  collector daemon below. See
  [Desktop app](https://x0k.github.io/mem2/desktop/).
- **Collector daemon** (`mem2-collect`, headless) — the same collector
  without a window, for a server, NAS or container: it runs on the
  machine where your files and mail are, extracts text locally, and
  posts it to your mem2. Ships as a bare binary (next to the server in
  the release archives), as the `ghcr.io/x0k/mem2-collect` Docker image
  (`full` with OCR/transcription tools, or slim `lite`), or under
  systemd. See [Files, mail and feeds](https://x0k.github.io/mem2/collector/).

## Documentation

The user guide lives in [`docs/`](docs) — installation, the browser
extension, Android and desktop apps, capturing, searching, retention,
keys, backup, and troubleshooting. Preview it with
`pnpm --filter mem2-docs run dev`.

For building a client, your running instance serves its own API reference at
`/api/v1/openapi.json`.

## License

MIT. See [`LICENSE`](LICENSE).
