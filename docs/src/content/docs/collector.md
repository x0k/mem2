---
title: Files, mail and feeds (collector)
description: Import documents, vaults, mail, chat exports, feeds and YouTube history with the user-hosted mem2-collect daemon.
---

**mem2-collect** is a small daemon that runs on *your* machine — where your
files, mail folders and feed credentials already are — extracts text
locally, and sends it to your mem2 server. The server never fetches
anything itself; the collector is the only part that reads your disk or
polls the network, and it only posts to `POST /api/v1/documents` with your API
key.

Prefer a window? The [desktop app](/desktop/) embeds the same collector
and shares this config file — add and edit sources in forms there
instead of editing YAML here.

## Quick start

Copy [`collector/mem2-collect.example.yaml`](https://github.com/x0k/mem2/blob/main/collector/mem2-collect.example.yaml)
from the repository, fill in your server URL and one or two sources, then:

```sh
export MEM2_API_KEY=<key from Settings → API keys>
mem2-collect --config mem2-collect.yaml --check   # validate config + probe connections
mem2-collect --config mem2-collect.yaml --once    # one pass, then exit
mem2-collect --config mem2-collect.yaml           # daemon: poll forever
mem2-collect --config mem2-collect.yaml --import ~/Downloads/report.pdf
```

A JSON Schema for the config is generated from the Rust types —
`mem2-collect --print-schema > collector.schema.json` — and committed as
[`collector/collector.schema.json`](https://github.com/x0k/mem2/blob/main/collector/collector.schema.json).
Point your editor at it (`# yaml-language-server: $schema:
./collector.schema.json` at the top of your config) for validation and
completion; a test keeps the committed copy in sync with the code.

Secrets stay in the environment: reference them with `token_env:` /
`password_env:` / `api_key_env:`, or as `${VAR}` inside a value. The
collector keeps a small state file (content hashes and feed/IMAP cursors)
next to the config; deleting it only costs a re-scan, because the server
deduplicates by `external_id`.

## Sources

Each source is one YAML block under `sources:`. Polling is per source
(`interval_secs`, defaulting to the global one); there are no filesystem
watchers to miss changes over Docker volumes or editor atomic saves.

| Type | What it imports | Identity (re-imports update in place) |
|---|---|---|
| `folder` | Only files under `path` matching a defined rule (glob/ext/content); a folder with no rules is a config error (PDF, EPUB, DOCX, Markdown, text, HTML, `.eml`, images (OCR), audio and video (embedded subtitles first, else ffmpeg audio → Whisper), Telegram `result.json`, WhatsApp `_chat.txt`, bookmark exports). A folder with no `only` rule is a config error — it imports nothing by default. An Obsidian vault is a folder with rules for `*.md`/`*.markdown` carrying per-rule `source_type: note`, `id_prefix: vault` (hidden dirs skipped) | `file:<source>:<path>` (vault: `vault:<source>:<path>`) |
| `maildir` | A maildir tree or folder of `.eml`; document attachments are extracted | `mail:<Message-ID>` |
| `imap` | A mailbox polled by UID (`BODY.PEEK` — mail stays unread) | `mail:<Message-ID>` |
| `rss` | RSS/Atom/podcast feeds; dedupes by GUID | `rss:<feed>:<GUID>` |
| `youtube_takeout` | Google Takeout `watch-history.json`/`.html` | `youtube:<video id>` |
| `youtube_api` | A channel's uploads via the YouTube Data API v3 | `youtube:<video id>` |

Podcasts prefer a **published transcript** (`<podcast:transcript>`); with
`transcribe: true` the collector instead downloads the audio enclosure
and transcribes it locally. The same rule applies to YouTube:
`fetch_transcripts: true` downloads each video's published subtitles with
`yt-dlp` — without it, a history import is metadata (title, channel,
watched time), which is usually all a history import needs. With
`transcribe: true` additionally set, videos without captions fall back
to downloading the audio track with yt-dlp and transcribing locally.
Which subtitle tracks are downloaded is the command's `--sub-langs`
choice; the fetch itself runs with `--ignore-errors` appended, so one
language failing (no such track, HTTP 429) does not abort the others.
Among the downloaded tracks, `tools.subtitle_languages` (default
`en, ru`, in preference order) picks the winner: an original-language
track in a preferred language first, then translations into the
preferred languages — so a Russian original beats an English
auto-translation, and a German original yields its English translation.
When a requested transcript cannot be obtained at all, the default
`on_transcript_error: fail` policy distinguishes why. A definitive
miss — no caption track in the requested languages, or the video
reported unavailable, private, or removed — is recorded for the
current fetch settings and not retried until they change (toggling
subtitle fetching or transcription, the error policy, or the
`fetch_subtitles` command re-attempts it). A transient failure
(network error, HTTP 429, a bot-wall challenge, a generic `yt-dlp`
exit) stays unrecorded but backs off across runs (1m → 5m → 15m →
1h) instead of re-running `yt-dlp` on every poll. Either way nothing
is captured metadata-only or sealed by accident; set
`on_transcript_error: fallback` on the source to keep the old
metadata-only entry instead. Long folder and Takeout runs also
checkpoint the collector state every 25 entries (the progress-log
cadence), so killing or upgrading mid-import loses at most one
checkpoint window — the next run resumes from the state file,
skipping everything already recorded. The one exception to the
opt-in is a one-shot GUI file capture of a Takeout export: there the
synthetic source enables subtitle fetching whenever a
`fetch_subtitles` tool is configured **and** the Capture page's
“Fetch YouTube subtitles” toggle is on (it is by default), and stays
metadata-only otherwise. Note the YouTube Data API has no
watch-history endpoint at all, which is why history comes from
Takeout.

## Local tools (OCR, Whisper, subtitles)

PDF text uses `pdftotext` when installed (best layout/CMap handling),
falling back to a built-in extractor. OCR follows the Paperless-ngx
model: unreadable PDFs are made readable via the `prepare_pdf`
capability on a temp copy (the source's `pdf_passwords` glob→password
entries are tried in order), and OCRmyPDF (sidecar text, per-page
skip) is preferred over the `pdftoppm` + `tesseract` pipeline when
present. `ocr_mode` is `auto` (default: OCR documents — or pages inside
mixed digital+scanned PDFs — with little embedded text), `force`, or
`skip`. Audio transcribes with a local Whisper binary or, when
`tools.stt.url` is explicitly configured, an OpenAI-compatible
STT API (`POST /audio/transcriptions`): the API is tried first and any
failure falls back to local Whisper. Files over the usual 25 MiB API
limit are segmented with ffmpeg and uploaded chunk by chunk,
transcripts concatenated. Chunking caps are `tools.stt.chunk_mb`
(MiB, default 20) and `tools.stt.chunk_secs` (seconds) — both may be
set, and the effective segment length is whichever cap hits first.
Nothing is auto-detected: a capability exists only when configured in
the `tools.commands` map with a command template using `{file}`,
`{dir}`, `{stem}` (and `{url}` for the yt-dlp commands, `{secs}` for
`segment_audio`, `{password}` for `prepare_pdf`, `{external_id}` for
`post_capture`). For tools that print their result to stdout `{dir}` is
the file's own folder; for tools that write files it is a fresh temp
folder created for that run.
Every integration goes through this one registry, named by task
(`extract_pdf_text`, `ocr_image`, `transcribe`, `ocr_pdf`,
`fetch_subtitles`, `extract_audio`, `prepare_pdf`, …) — the binary choice
lives only in the template value. The
Docker image ships the binaries, but the config must still name them:

```yaml
tools:
  commands:
    ocr_pdf: "ocrmypdf --skip-text {file} {dir}/{stem}-ocr.pdf --sidecar {dir}/{stem}.txt"
    transcribe: "whisper {file} --model base --output_format txt --output_dir {dir}"
    fetch_subtitles: "yt-dlp --skip-download --write-auto-subs --write-subs --sub-langs en.* --sub-format vtt --output {dir}/{stem} {url}"
  ocr_mode: auto
  subtitle_languages: [en, ru] # preferred order for picking among downloaded tracks
# per-source, on any source:
#   pdf_passwords:
#     "bank/*.pdf": "hunter2"
```

Commands run without a shell, so filenames cannot inject anything.
Unchanged files are never re-extracted: the state file records size,
mtime and content hash per file, so OCR/Whisper only run on new bytes.
State (and IMAP cursors) only advance for items the server actually
accepted — a failed capture is retried on the next poll, never silently
skipped. Editing rules, hooks or `ocr_mode` changes the state
fingerprint, so affected files are re-evaluated automatically.

## Rules and hooks

Sources can carry consumption rules (modelled on Paperless-ngx
consumption templates, kept small): all specified matchers must match —
`path_glob`, `filename_glob`, `ext`, `from_contains`,
`subject_contains`, `content_contains`, `content_regex` — then actions
apply in order: `skip`, `title_template`, `body_prefix`, `body_suffix`,
`source_type`. Scope is defined by the rules themselves: a folder
source imports a file only when at least one rule matches it (a folder
with no rules is a config error); matching `skip` rules then exclude it,
other matching rules transform it. Import-everything is spelled out as
a catch-all `path_glob: "*"` rule. Templates substitute
`{title}`, `{stem}`, `{filename}`,
`{relpath}`, `{ext}`. A `skip` rule matching only on path/name/ext drops
the file before extraction, so excluded scans cost no OCR.

Hooks mirror Paperless's pre/post-consume scripts without a shell:
`pre_extract` (global `tools:` or per-source) runs a command template on
a **temp copy** of each binary file — your script edits the copy in
place and extraction uses it; originals are never modified.
`post_capture` runs after the server accepts a file's captures, with
`{external_id}` substituted.

## Running it as a service

Bare binary (from a release tarball or `cargo build -p mem2-collect`),
the published Docker images (built from `collector/Dockerfile`), or a
systemd unit — the shape is the same everywhere. Two variants are
published per release: **`full`** (default `latest`/`full` tags —
poppler, tesseract, ocrmypdf, qpdf, ffmpeg and a pinned yt-dlp included
for OCR/transcription) and **`lite`** (`lite` / `<version>-lite` tags —
slim base only, no tool binaries; pure-Rust extraction paths only,
capabilities available only if you mount your own binaries):

```sh
docker run -d --name mem2-collect \
  -v /path/to/collect.yaml:/config/collect.yaml:ro \
  -v mem2-collect-state:/state \
  -v ~/Documents:/sources/documents:ro \
  --network host \
  ghcr.io/x0k/mem2-collect:latest
# (set state_file: /state/mem2-collect.state.json in the config;
# host networking lets it reach a loopback mem2 server)
```

```ini
# /etc/systemd/system/mem2-collect.service
[Unit]
Description=mem2 collector
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/usr/local/bin/mem2-collect --config /etc/mem2-collect.yaml
EnvironmentFile=/etc/mem2-collect.env   # MEM2_API_KEY=…, IMAP/YouTube secrets
Restart=on-failure
```

Keep the config file's secrets out of the file itself (use `*_env:`), and
point `state_file:` somewhere writable and backed up — losing it costs a
re-import, not data, because the server answers `duplicate` for anything
already captured.

On NixOS no hand-written unit is needed: the flake packages the daemon
(`nix build .#mem2-collect`) and ships a module that renders the same unit
from a declarative `config` attribute set — exactly the
`mem2-collect.yaml` shape (secrets still come from an environment file —
never put them in `config`, which lands in the world-readable store):

```nix
services.mem2-collect = {
  enable = true;
  environmentFile = "/run/secrets/mem2-collect.env"; # MEM2_API_KEY=…
  user = "you"; # omit for a dynamic user (files must then be readable by it)
  readOnlyPaths = [ "/home/you/inbox" ];
  config = {
    server.url = "http://127.0.0.1:8799";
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

`config` source paths must be absolute (relative ones would resolve
against the generated config in the Nix store). Prefer a hand-written
file? Set `configFile` instead of `config`. (The pre-rename
`settings` spelling still works as an alias.) Under home-manager the
same module renders a systemd *user* service from the same option
(`services.mem2-collect` in `homeModules.default`).

External extraction programs are declared with `extraPackages`,
which puts them on the service's `PATH` for the `tools.commands`
templates in `config` (templates run without a shell; bare binary
names resolve through that `PATH`, or interpolate an absolute store
path such as `"${pkgs.yt-dlp}/bin/yt-dlp …"`):

```nix
services.mem2-collect = {
  extraPackages = [ pkgs.yt-dlp pkgs.ffmpeg pkgs.poppler-utils pkgs.tesseract ];
  config.tools.commands = {
    fetch_subtitles = "yt-dlp --skip-download --write-auto-subs --write-subs --sub-langs en.*,ru.* --sub-format vtt --output {dir}/{stem} {url}";
    extract_pdf_text = "pdftotext -layout {file} -";
    ocr_image = "tesseract {file} stdout";
  };
};
```

With `configFile`, write the same `tools:` block in the file itself;
`extraPackages` still applies.
