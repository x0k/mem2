---
default: minor
---

# mem2-collect: user-hosted collector daemon

A new `mem2-collect` binary (workspace crate `collector/`) imports local files and external services into mem2 from your own machine — the server still never fetches anything. One YAML config declares sources: watched folders (PDF/EPUB/DOCX/Markdown, Obsidian vaults as folder sources, chat exports, bookmark exports, images, audio and video), maildir and IMAP mail, RSS/podcast feeds, and YouTube history (Takeout exports) plus channel uploads (Data API). Files are scoped only by explicitly defined matching rules (`path_glob`, `filename_glob`, `ext`, mail header/content matchers); documents matching no rule are ignored, and `skip: true` rules exclude matches before extraction.

External integrations are wired through one capability registry (`tools.commands`): the collector asks by task (`extract_pdf_text`, `ocr_pdf`, `transcribe`, `fetch_subtitles`, …) and you supply the command template — nothing is auto-detected. Transcription prefers published subtitles/transcripts, then a configured STT API (with size-based chunking for uploads over 25 MiB), then local Whisper; PDFs go through text extraction, `prepare_pdf` for encrypted/invalid files (per-source `pdf_passwords` glob→password map), and OCRmyPDF/tesseract for scans. State only advances for captures the server accepted, and `--check` validates the config and probes every configured connection.

Deployment: release tarballs now ship `mem2-collect` next to `mem2`, and the collector image is published in two variants — `full` (default `latest`, with poppler/tesseract/ocrmypdf/qpdf/ffmpeg and a pinned yt-dlp) and `lite` (`<version>-lite`, no tool binaries, pure-Rust paths only). A generated JSON Schema for the config (`mem2-collect --print-schema`, committed as `collector/collector.schema.json`) drives editor validation and completion. See the new [collector documentation page](https://x0k.github.io/mem2/collector/).
