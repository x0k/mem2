# mem2-collect

The user-hosted collector for mem2: one small daemon that watches folders
and polls services on **your** machine, extracts text locally (OCR and
Whisper included), and posts captures to your mem2 server. The server
stays network-quiet — it never fetches pages, feeds or mail itself.

```sh
cargo build --release -p mem2-collect
cp collector/mem2-collect.example.yaml mem2-collect.yaml   # edit it
export MEM2_API_KEY=<key from mem2 Settings → API keys>
./target/release/mem2-collect --config mem2-collect.yaml --once
./target/release/mem2-collect --config mem2-collect.yaml   # daemon
```

`mem2-collect --print-schema > collector.schema.json` generates a JSON
Schema for editor validation/completion (also committed as
`collector/collector.schema.json`).

Or with the published Docker images — `ghcr.io/x0k/mem2-collect:latest`
(full, with poppler/tesseract/ocrmypdf/qpdf/ffmpeg/yt-dlp) or
`:lite` (slim, no tool binaries; pure-Rust paths only) — or under systemd. The
config is one YAML file either way. Full documentation:
the [collector page](https://x0k.github.io/mem2/collector/) in the mem2
docs.

Source types: `folder` (PDF/EPUB/DOCX/MD — an Obsidian vault is a folder
with rules for `*.md` (`source_type: note` on the rule), `id_prefix: vault` —
Telegram and WhatsApp exports, bookmark exports, images/audio/video via
local OCR, Whisper or an STT API), `maildir`, `imap`, `rss` (podcasts prefer published
transcripts, else local Whisper), `youtube_takeout` (watch history) and
`youtube_api` (channel uploads). Re-imports update in place via stable
`external_id`s; a local state file makes unchanged files cost a directory
walk instead of a re-extraction.
