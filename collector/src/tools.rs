//! External extraction tools: `pdftotext`, `tesseract`, `whisper`.
//!
//! These are heavyweight native programs with their own ecosystems; the
//! collector shells out to whatever the user has installed instead of
//! linking them. Commands come from config templates with `{file}`, `{dir}`
//! and `{stem}` placeholders, split into argv here — never through a shell,
//! so a hostile filename cannot become a second command.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context as _, Result, bail};
use tokio::process::Command;

use crate::config::{CommandsConfig, ToolsConfig};

/// Spawn a configured tool without a console window flashing on Windows
/// (a GUI-subsystem host has no console; spawned console tools would
/// otherwise allocate one per call). No-op on other platforms.
fn tool_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    // A dropped run future (e.g. the GUI's command task going away)
    // kills the tool subprocess instead of leaving it orphaned.
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: the tool still inherits stdio pipes, it just
        // gets no window of its own.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Upload ceiling of common STT APIs (OpenAI-compatible endpoints: 25 MiB).
pub const STT_MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// One transcription provider tried in order. The STT API entry is
/// present only when `tools.stt.url` is explicitly configured.
#[derive(Debug, Clone)]
pub enum Transcriber {
    SttApi,
    Command(String),
}

/// Resolved capabilities from explicit config only (nothing is
/// auto-detected from PATH).
/// Call sites ask for capabilities by name (`command("ocr_pdf")`)
/// instead of depending on concrete tools.
#[derive(Debug, Clone)]
pub struct Tools {
    pub commands: CommandsConfig,
    pub transcribers: Vec<Transcriber>,
    /// `auto` | `force` | `skip` for PDF OCR (config-validated).
    pub ocr_mode: String,
    pub stt_api_url: Option<String>,
    pub stt_model: String,
    pub stt_api_key: Option<String>,
    pub stt_language: Option<String>,
    pub stt_chunk_secs: u64,
    pub ocr_below_chars: usize,
    /// Preferred subtitle languages (base codes, preference order) for
    /// ranking downloaded YouTube subtitle tracks; empty = no preference.
    pub subtitle_languages: Vec<String>,
}

impl Tools {
    pub fn resolve(cfg: &ToolsConfig) -> Tools {
        // Both caps may apply; effective segment length is the minimum.
        // The MiB cap converts at fixed WAV rate (16 kHz mono 16-bit =
        // 32,000 bytes/second). Neither set: default 20 MiB cap.
        let mb_secs = cfg
            .stt
            .chunk_mb
            .filter(|m| *m > 0)
            .map(|mb| (mb * 1024 * 1024 / 32_000).max(1));
        let secs_cap = cfg.stt.chunk_secs.filter(|s| *s > 0);
        let stt_chunk_secs = match (mb_secs, secs_cap) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => 20 * 1024 * 1024 / 32_000,
        };
        let stt_api_key = if cfg.stt.url.is_some() {
            let var = cfg.stt.api_key_env.as_deref().unwrap_or("OPENAI_API_KEY");
            let key = std::env::var(var).ok().filter(|v| !v.trim().is_empty());
            if key.is_none() {
                tracing::warn!(
                    var,
                    "tools.stt.url is set but the STT API key env var is unset; STT API calls will be unauthenticated"
                );
            }
            key
        } else {
            None
        };
        let commands = cfg.commands.clone();
        let mut transcribers = Vec::new();
        if cfg.stt.url.is_some() {
            transcribers.push(Transcriber::SttApi);
        }
        if let Some(w) = commands.get("transcribe") {
            transcribers.push(Transcriber::Command(w.to_string()));
        }
        Tools {
            commands,
            transcribers,
            stt_api_url: cfg.stt.url.clone(),
            stt_model: cfg
                .stt
                .model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| "whisper-1".to_string()),
            stt_api_key,
            stt_language: cfg.stt.language.clone(),
            stt_chunk_secs,
            ocr_mode: cfg
                .ocr_mode
                .as_deref()
                .map(|m| m.trim().to_ascii_lowercase())
                .filter(|m| matches!(m.as_str(), "auto" | "force" | "skip"))
                .unwrap_or_else(|| "auto".to_string()),
            ocr_below_chars: cfg.ocr_below_chars.unwrap_or(300),
            subtitle_languages: cfg
                .subtitle_languages
                .iter()
                .map(|l| l.trim().to_ascii_lowercase())
                .filter(|l| !l.is_empty())
                .collect(),
        }
    }

    pub fn command(&self, name: &str) -> Option<&str> {
        self.commands.get(name)
    }

    pub fn has_ocr(&self) -> bool {
        self.command("ocr_image").is_some() || self.command("ocr_pdf").is_some()
    }

    pub fn ocr_allowed(&self) -> bool {
        self.ocr_mode != "skip" && self.has_ocr()
    }

    pub fn has_transcribe_command(&self) -> bool {
        self.command("transcribe").is_some()
    }

    pub fn has_transcription(&self) -> bool {
        !self.transcribers.is_empty()
    }

    pub fn has_stt_api(&self) -> bool {
        matches!(self.transcribers.first(), Some(Transcriber::SttApi))
    }

    /// Run a template with explicit `{placeholder}` substitutions (values
    /// are inserted verbatim into argv; still no shell). Returns stdout.
    pub async fn run_template_map(&self, template: &str, subs: &[(&str, &str)]) -> Result<String> {
        let argv = split_template(template);
        if argv.is_empty() {
            bail!("empty tool command");
        }
        let argv: Vec<String> = argv
            .iter()
            .map(|a| {
                let mut out = a.clone();
                for (k, v) in subs {
                    out = out.replace(&format!("{{{k}}}"), v);
                }
                out
            })
            .collect();
        let out = tool_command(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("run tool {}", argv[0]))?;
        if !out.status.success() {
            bail!(
                "tool {} failed ({}): {}",
                argv[0],
                out.status,
                truncate(&String::from_utf8_lossy(&out.stderr), 400)
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Whole-PDF OCR via the configured sidecar template (ocrmypdf): run on
    /// the original file, read `{stem}.txt` (or any `.txt`) from the temp
    /// dir it wrote. Returns the sidecar text.
    pub async fn ocr_pdf_sidecar(&self, file: &Path) -> Result<String> {
        let template = self
            .command("ocr_pdf")
            .context("no whole-PDF OCR tool configured (tools.commands.ocr_pdf)")?;
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = temp_dir(format!("mem2-ocrmypdf-{}", std::process::id()))?;
        let result = async {
            self.run_template_map(
                template,
                &[
                    ("file", &file.to_string_lossy()),
                    ("dir", &dir.to_string_lossy()),
                    ("stem", &stem),
                ],
            )
            .await
            .context("run whole-PDF OCR")?;
            let preferred = dir.join(format!("{stem}.txt"));
            let mut candidates = vec![preferred];
            let mut all: Vec<PathBuf> = Vec::new();
            collect_files(&dir, &mut all);
            all.retain(|p| {
                p.extension()
                    .map(|e| e.eq_ignore_ascii_case("txt"))
                    .unwrap_or(false)
            });
            all.sort();
            candidates.extend(all);
            for c in candidates {
                if let Ok(t) = std::fs::read_to_string(&c)
                    && !t.trim().is_empty()
                {
                    return Ok(t);
                }
            }
            anyhow::bail!(
                "whole-PDF OCR produced no sidecar text for {}",
                file.display()
            )
        }
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// Run a `{file}/{dir}/{stem}` template; returns stdout. Used for tools
    /// whose contract is text-on-stdout (`pdftotext -`, `tesseract … stdout`).
    pub async fn run_template(&self, template: &str, file: &Path) -> Result<String> {
        let dir = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let argv = split_template(template);
        if argv.is_empty() {
            bail!("empty tool command");
        }
        let argv: Vec<String> = argv
            .iter()
            .map(|a| {
                a.replace("{file}", &file.to_string_lossy())
                    .replace("{dir}", &dir.to_string_lossy())
                    .replace("{stem}", &stem)
            })
            .collect();
        let out = tool_command(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("run tool {}", argv[0]))?;
        if !out.status.success() {
            bail!(
                "tool {} failed ({}): {}",
                argv[0],
                out.status,
                truncate(&String::from_utf8_lossy(&out.stderr), 400)
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Transcribe via the configured STT API (OpenAI-compatible
    /// `POST /audio/transcriptions`). Multipart upload; expects
    /// `{"text": …}` JSON (plain-text responses accepted too).
    pub async fn transcribe_api(&self, file: &Path) -> Result<String> {
        let url = self
            .stt_api_url
            .as_deref()
            .context("no STT API configured (tools.stt.url)")?
            .to_string();
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(1800))
            .build()
            .context("build STT HTTP client")?;
        let size = tokio::fs::metadata(file)
            .await
            .with_context(|| format!("stat audio {}", file.display()))?
            .len();
        if size <= STT_MAX_UPLOAD_BYTES as u64 {
            let bytes = tokio::fs::read(file)
                .await
                .with_context(|| format!("read audio {}", file.display()))?;
            let filename = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "audio".to_string());
            return self.stt_upload(&client, &url, bytes, filename).await;
        }
        // Over the provider limit: segment with ffmpeg, upload each chunk,
        // concatenate. A chunk still over the limit fails the whole API
        // attempt (the caller falls back to local Whisper).
        let template = self.command("segment_audio").context(
            "file exceeds the STT API 25 MiB limit and no chunking tool is configured \
             (tools.commands.segment_audio); local Whisper fallback applies",
        )?;
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "audio".to_string());
        let dir = temp_dir(format!("mem2-sttchunks-{}", std::process::id()))?;
        let secs = self.stt_chunk_secs.to_string();
        let result = async {
            self.run_template_map(
                template,
                &[
                    ("file", &file.to_string_lossy()),
                    ("dir", &dir.to_string_lossy()),
                    ("stem", &stem),
                    ("secs", &secs),
                ],
            )
            .await
            .context("segment audio for STT API")?;
            let mut chunks: Vec<PathBuf> = Vec::new();
            collect_files(&dir, &mut chunks);
            chunks.retain(|p| {
                p.extension()
                    .map(|e| {
                        ["wav", "mp3", "m4a", "opus", "flac", "ogg"]
                            .iter()
                            .any(|x| e.eq_ignore_ascii_case(x))
                    })
                    .unwrap_or(false)
            });
            chunks.sort();
            if chunks.is_empty() {
                bail!("audio segmentation produced no chunks");
            }
            let mut texts: Vec<String> = Vec::new();
            for chunk in &chunks {
                let bytes = tokio::fs::read(chunk)
                    .await
                    .with_context(|| format!("read audio chunk {}", chunk.display()))?;
                if bytes.len() > STT_MAX_UPLOAD_BYTES {
                    bail!(
                        "STT chunk {} is {} bytes, still over the 25 MiB limit; \
                         lower tools.stt.chunk_mb",
                        chunk.display(),
                        bytes.len()
                    );
                }
                let name = chunk
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "chunk.wav".to_string());
                let text = self.stt_upload(&client, &url, bytes, name).await?;
                if !text.trim().is_empty() {
                    texts.push(text.trim().to_string());
                }
            }
            Ok(texts.join("\n"))
        }
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    async fn stt_upload(
        &self,
        client: &reqwest::Client,
        url: &str,
        bytes: Vec<u8>,
        filename: String,
    ) -> Result<String> {
        let ext_lc = Path::new(&filename)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let mime = match ext_lc.as_str() {
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "m4a" => "audio/mp4",
            "flac" => "audio/flac",
            "ogg" => "audio/ogg",
            "opus" => "audio/opus",
            "aac" => "audio/aac",
            "webm" => "audio/webm",
            _ => "application/octet-stream",
        };
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(filename)
            .mime_str(mime)
            .context("build STT upload part")?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("model", self.stt_model.clone())
            .text("response_format", "json");
        if let Some(language) = &self.stt_language {
            form = form.text("language", language.clone());
        }
        let mut req = client.post(url).multipart(form);
        if let Some(key) = &self.stt_api_key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.context("POST STT API")?;
        let status = resp.status();
        let text = resp.text().await.context("read STT API response")?;
        if !status.is_success() {
            bail!("STT API failed (HTTP {status}): {}", truncate(&text, 300));
        }
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(v) => Ok(v
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or_default()
                .to_string()),
            Err(_) => Ok(text.trim().to_string()),
        }
    }

    /// Transcribe an audio file by trying each configured provider in
    /// order (STT API first when configured, then the Whisper command).
    /// Empty or failed providers fall through to the next.
    pub async fn transcribe(&self, file: &Path) -> Result<String> {
        if self.transcribers.is_empty() {
            bail!("no transcription tool configured (tools.commands.transcribe, or tools.stt.url)");
        }
        let mut last_err: Option<anyhow::Error> = None;
        for provider in &self.transcribers {
            let result = match provider {
                Transcriber::SttApi => self.transcribe_api(file).await,
                Transcriber::Command(template) => self.run_whisper_command(template, file).await,
            };
            match result {
                Ok(text) if !text.trim().is_empty() => return Ok(text),
                Ok(_) => {
                    tracing::warn!(file = %file.display(), provider = ?provider, "transcription provider returned empty transcript; trying next");
                }
                Err(e) => {
                    tracing::warn!(file = %file.display(), provider = ?provider, error = %format!("{e:#}"), "transcription provider failed; trying next");
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => bail!(
                "no transcription provider produced a transcript for {}",
                file.display()
            ),
        }
    }

    async fn run_whisper_command(&self, template: &str, file: &Path) -> Result<String> {
        let stdout = self.run_template(template, file).await?;
        if !stdout.trim().is_empty() {
            return Ok(stdout);
        }
        let dir = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for candidate in [dir.join(format!("{stem}.txt")), file.with_extension("txt")] {
            if let Ok(text) = std::fs::read_to_string(&candidate)
                && !text.trim().is_empty()
            {
                let _ = std::fs::remove_file(&candidate);
                return Ok(text);
            }
        }
        bail!("whisper produced no transcript for {}", file.display())
    }

    /// Video -> transcript: embedded subtitles first (ffmpeg stdout SRT),
    /// else extract the audio track to a temp WAV and transcribe it.
    pub async fn transcribe_video(&self, file: &Path) -> Result<String> {
        if let Some(template) = self.command("extract_subtitles")
            && let Ok(srt) = self.run_template(template, file).await
        {
            let text = crate::text::strip_cue_timings(&srt);
            if !text.trim().is_empty() {
                return Ok(text);
            }
        }
        let template = self.command("extract_audio").context(
            "video transcription needs ffmpeg (tools.commands.extract_audio) or subtitles",
        )?;
        if !self.has_transcription() {
            bail!(
                "video transcription needs whisper (tools.commands.transcribe) or an STT API (tools.stt.url) when no embedded subtitles are found"
            );
        }
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = temp_dir(format!("mem2-video-{}", std::process::id()))?;
        let result = async {
            self.run_template_map(
                template,
                &[
                    ("file", &file.to_string_lossy()),
                    ("dir", &dir.to_string_lossy()),
                    ("stem", &stem),
                ],
            )
            .await
            .context("extract audio from video")?;
            let audio = find_audio_file(&dir).context("audio extraction produced no audio file")?;
            self.transcribe(&audio).await
        }
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// Download a remote video's audio track (yt-dlp) and transcribe it.
    /// Used when a video has no published captions.
    pub async fn youtube_audio_transcript(&self, url: &str, video_id: &str) -> Result<String> {
        let template = self
            .command("download_audio")
            .context("no yt-dlp audio tool configured (tools.commands.download_audio)")?;
        if !self.has_transcription() {
            bail!(
                "audio transcription needs whisper (tools.commands.transcribe) or an STT API (tools.stt.url)"
            );
        }
        let dir = temp_dir(format!("mem2-ytaudio-{}-{}", std::process::id(), video_id))?;
        let result = async {
            self.run_template_map(
                template,
                &[
                    ("url", url),
                    ("dir", &dir.to_string_lossy()),
                    ("stem", video_id),
                ],
            )
            .await
            .context("download video audio")?;
            let audio = find_audio_file(&dir).context("yt-dlp produced no audio file")?;
            self.transcribe(&audio).await
        }
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// OCR a scanned PDF: render pages with pdftoppm (when available) and
    /// OCR each, else hand the PDF itself to the OCR tool (tesseract ≥ 4
    /// with libpoppler does this). Returns the joined text.
    pub async fn ocr_pdf(&self, file: &Path) -> Result<String> {
        let ocr_template = self
            .command("ocr_image")
            .context("no OCR tool configured (tools.commands.ocr_image)")?
            .to_string();
        if let Some(pages_template) = self.command("render_pdf_pages") {
            let dir = temp_dir(format!("mem2-ocr-{}", std::process::id()))?;
            // {dir} is the temp folder the rendered pages are collected
            // from — run_template would substitute the PDF's own folder.
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let result = async {
                self.run_template_map(
                    pages_template,
                    &[
                        ("file", &file.to_string_lossy()),
                        ("dir", &dir.to_string_lossy()),
                        ("stem", &stem),
                    ],
                )
                .await
                .context("render PDF pages for OCR")?;
                let mut pages: Vec<PathBuf> = Vec::new();
                collect_pngs(&dir, &mut pages);
                pages.sort();
                if pages.is_empty() {
                    bail!("page rendering produced no pages");
                }
                let mut text = String::new();
                for page in &pages {
                    let t = self.run_template(&ocr_template, page).await?;
                    if !t.trim().is_empty() {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(t.trim_end());
                    }
                }
                Ok(text)
            }
            .await;
            let _ = std::fs::remove_dir_all(&dir);
            return result;
        }
        self.run_template(&ocr_template, file).await
    }

    pub fn has_youtube_transcripts(&self) -> bool {
        self.command("fetch_subtitles").is_some()
    }

    /// Fetch a video's published subtitles with yt-dlp into a temp dir and
    /// return them as plain spoken lines (cue timings stripped).
    pub async fn youtube_transcript(&self, url: &str, video_id: &str) -> Result<String> {
        let template = self
            .command("fetch_subtitles")
            .context("no yt-dlp tool configured (tools.commands.fetch_subtitles)")?;
        let dir = temp_dir(format!("mem2-yt-{}-{}", std::process::id(), video_id))?;
        let fake_file = dir.join(format!("{video_id}.url"));
        let run = self
            .run_template_subs(template, &fake_file, url, &dir, video_id)
            .await;
        let mut candidates: Vec<PathBuf> = Vec::new();
        collect_files(&dir, &mut candidates);
        candidates.retain(|p| {
            p.extension()
                .map(|e| {
                    ["vtt", "srt", "txt", "ass"]
                        .iter()
                        .any(|x| e.eq_ignore_ascii_case(x))
                })
                .unwrap_or(false)
        });
        candidates.sort();
        rank_subtitle_candidates(&mut candidates, video_id, &self.subtitle_languages);
        let mut found = String::new();
        for c in &candidates {
            if let Ok(t) = std::fs::read_to_string(c)
                && !t.trim().is_empty()
            {
                found = t;
                break;
            }
        }
        let stripped = crate::text::strip_cue_timings(&found);
        let text = if !stripped.trim().is_empty() {
            if run.is_err() {
                tracing::warn!(
                    video_id,
                    "yt-dlp exited nonzero but produced subtitles; using them"
                );
            }
            Ok(stripped)
        } else {
            match run {
                Ok(()) => Ok(stripped),
                Err(e) => Err(e),
            }
        };
        let _ = std::fs::remove_dir_all(&dir);
        text
    }

    async fn run_template_subs(
        &self,
        template: &str,
        file: &Path,
        url: &str,
        dir: &Path,
        stem: &str,
    ) -> Result<()> {
        let argv = split_template(template);
        if argv.is_empty() {
            bail!("empty yt-dlp command");
        }
        let mut argv: Vec<String> = argv
            .iter()
            .map(|a| {
                a.replace("{url}", url)
                    .replace("{file}", &file.to_string_lossy())
                    .replace("{dir}", &dir.to_string_lossy())
                    .replace("{stem}", stem)
            })
            .collect();
        // One language's subtitle error (missing track, HTTP 429, ...)
        // must not abort the remaining `--sub-langs` downloads: without
        // this, `en.*,ru.*` templates never reach `ru` when `en` fails.
        // Appended only when the template does not already ask for it;
        // yt-dlp still exits nonzero on partial failure, and the caller
        // salvages whichever subtitle files were produced.
        if !argv.iter().any(|a| a == "--ignore-errors" || a == "-i") {
            argv.push("--ignore-errors".to_string());
        }
        let out = tool_command(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .with_context(|| format!("run tool {}", argv[0]))?;
        if !out.status.success() {
            bail!(
                "tool {} failed ({}): {}",
                argv[0],
                out.status,
                truncate(&String::from_utf8_lossy(&out.stderr), 400)
            );
        }
        Ok(())
    }

    /// OCR a single image file.
    pub async fn ocr_image(&self, file: &Path) -> Result<String> {
        let template = self
            .command("ocr_image")
            .context("no OCR tool configured (tools.commands.ocr_image)")?;
        self.run_template(template, file).await
    }
}

fn find_audio_file(dir: &Path) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = Vec::new();
    collect_files(dir, &mut files);
    files.retain(|p| {
        p.extension()
            .map(|e| {
                ["wav", "mp3", "m4a", "opus", "flac", "ogg"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            })
            .unwrap_or(false)
    });
    files.sort();
    files.into_iter().next()
}

/// The subtitle language tag of a downloaded track file
/// (`<stem>.<lang>.<ext>`), lowercased; `None` when the name does not
/// have the expected shape.
fn subtitle_lang_of(path: &Path, video_id: &str) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let rest = name.strip_prefix(video_id)?.strip_prefix('.')?;
    let lang = rest.rsplit_once('.')?.0;
    Some(lang.to_ascii_lowercase())
}

/// Preference key for one downloaded track (lower is better), given
/// the video's original language (when an `<orig>-orig` ASR track is
/// present it names it) and the configured preference list:
/// 0 = original track in a preferred language (plain manual sub-track
/// before the `<orig>-orig` ASR track before regional variants),
/// 1 = exact preferred-language track (manual original in a language
/// with no ASR track, or a translation into the preferred language),
/// 2 = regional variant of a preferred language (`en-US`, ...),
/// 3 = anything else. The second element is the preference index.
fn subtitle_rank(lang: &str, orig: Option<&str>, preferred: &[String]) -> (u8, usize, u8) {
    if let Some(orig) = orig
        && let Some(index) = preferred.iter().position(|p| p == orig)
    {
        if lang == orig {
            return (0, index, 0);
        }
        if lang == format!("{orig}-orig") {
            return (0, index, 1);
        }
        if lang.starts_with(&format!("{orig}-")) {
            return (0, index, 2);
        }
    }
    for (index, pref) in preferred.iter().enumerate() {
        if lang == pref {
            return (1, index, 0);
        }
    }
    for (index, pref) in preferred.iter().enumerate() {
        if lang.starts_with(&format!("{pref}-")) {
            return (2, index, 0);
        }
    }
    (3, usize::MAX, 0)
}

/// Order downloaded subtitle tracks by preference (stable, so the
/// pre-sorted filename order breaks ties): original-language tracks
/// in a preferred language first, then translations into the
/// preferred languages in list order, then anything else. With no
/// preference list configured the sorted order stands.
fn rank_subtitle_candidates(candidates: &mut [PathBuf], video_id: &str, preferred: &[String]) {
    if preferred.is_empty() || candidates.len() < 2 {
        return;
    }
    let orig = candidates
        .iter()
        .filter_map(|p| subtitle_lang_of(p, video_id))
        .find_map(|lang| lang.strip_suffix("-orig").map(str::to_string));
    candidates.sort_by_cached_key(|p| {
        let lang = subtitle_lang_of(p, video_id).unwrap_or_default();
        subtitle_rank(&lang, orig.as_deref(), preferred)
    });
}

pub(crate) fn temp_dir(name: String) -> Result<PathBuf> {
    // Unique per call, not just per process: a GUI host may poll sources
    // concurrently, and pid-named dirs would collide (and leak when an
    // AV scanner holds a just-written file open on Windows).
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{name}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).context("create OCR temp directory")?;
    Ok(dir)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                out.push(p);
            }
        }
    }
}

fn collect_pngs(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .map(|e| e.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
            {
                out.push(p);
            }
        }
    }
}

/// Split a command template into argv, honouring single/double quotes and
/// backslash escapes. Placeholders survive untouched. On Windows a
/// backslash is a path separator, not an escape (CommandLineToArgvW
/// semantics): it stays literal except `\"` inside double quotes, so
/// `C:\tools\ffmpeg.exe "{dir}\page"` survives intact.
pub fn split_template(template: &str) -> Vec<String> {
    const WINDOWS: bool = cfg!(windows);
    let mut argv = Vec::new();
    let mut cur = String::new();
    let mut chars = template.chars().peekable();
    let mut quote: Option<char> = None;
    let mut has_arg = false;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' && WINDOWS {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        cur.push('"');
                    } else {
                        cur.push('\\');
                    }
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has_arg = true;
                }
                '\\' if WINDOWS => {
                    cur.push('\\');
                    has_arg = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                        has_arg = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has_arg || !cur.is_empty() {
                        argv.push(std::mem::take(&mut cur));
                        has_arg = false;
                    }
                }
                c => {
                    cur.push(c);
                    has_arg = true;
                }
            },
        }
    }
    if has_arg || !cur.is_empty() {
        argv.push(cur);
    }
    argv
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.trim().to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_splitting_honours_quotes() {
        assert_eq!(
            split_template("tesseract {file} stdout --psm 1"),
            vec!["tesseract", "{file}", "stdout", "--psm", "1"]
        );
        assert_eq!(
            split_template(r#"whisper "{file}" --model "base model""#),
            vec!["whisper", "{file}", "--model", "base model"]
        );
    }

    // Outside quotes a backslash escapes the next char on unix; on Windows
    // it is a literal path separator (see the windows test below).
    #[cfg(unix)]
    #[test]
    fn template_splitting_escapes_spaces_outside_quotes() {
        assert_eq!(
            split_template(r"tool a\ b {dir}/x"),
            vec!["tool", "a b", "{dir}/x"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn template_splitting_keeps_windows_backslashes() {
        assert_eq!(
            split_template(r"C:\tools\pdftotext.exe -layout {file} -"),
            vec![r"C:\tools\pdftotext.exe", "-layout", "{file}", "-"]
        );
        assert_eq!(
            split_template(r#"ffmpeg -i "{dir}\in.wav" "{dir}\out.wav""#),
            vec!["ffmpeg", "-i", r"{dir}\in.wav", r"{dir}\out.wav"]
        );
        // No escaping outside quotes either: `\` stays attached to `a`.
        assert_eq!(
            split_template(r"tool a\ b {dir}/x"),
            vec!["tool", r"a\", "b", "{dir}/x"]
        );
    }

    // The subtitle runner appends --ignore-errors so one language's
    // failure (missing track, HTTP 429) does not abort the remaining
    // --sub-langs downloads: the fake tool only produces its file
    // when the flag is present.
    #[cfg(unix)]
    #[tokio::test]
    async fn subtitle_fetch_passes_ignore_errors() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "mem2-tools-subs-ignore-errors-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
             if [ \"$4\" != \"--ignore-errors\" ]; then exit 9; fi\n\
             printf 'WEBVTT\\n\\n00:00.000 --> 00:01.000\\nprivet\\n' > \"$2/$3.ru.vtt\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let tools = Tools::resolve(&crate::config::ToolsConfig {
            commands: CommandsConfig {
                fetch_subtitles: Some(format!("{} {{url}} {{dir}} {{stem}}", script.display())),
                ..Default::default()
            },
            ..Default::default()
        });
        let text = tools
            .youtube_transcript("https://www.youtube.com/watch?v=vid123", "vid123")
            .await
            .unwrap();
        assert!(text.contains("privet"), "{text:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subtitle_ranking_prefers_original_then_translations() {
        let preferred = vec!["en".to_string(), "ru".to_string()];
        let ranked = |names: &[&str]| {
            let mut candidates: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
            candidates.sort();
            rank_subtitle_candidates(&mut candidates, "vid", &preferred);
            candidates
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        // Original en: manual en beats en-orig ASR beats ru-orig.
        assert_eq!(
            ranked(&["vid.ru-orig.vtt", "vid.en.vtt", "vid.en-orig.vtt"]),
            vec!["vid.en.vtt", "vid.en-orig.vtt", "vid.ru-orig.vtt"]
        );
        // Original ru (preferred): ru manual + ru-orig beat the en
        // translation even though en is first in the list.
        assert_eq!(
            ranked(&["vid.en.vtt", "vid.ru-orig.vtt", "vid.ru.vtt"]),
            vec!["vid.ru.vtt", "vid.ru-orig.vtt", "vid.en.vtt"]
        );
        // Original de (not preferred): translations in list order win.
        assert_eq!(
            ranked(&["vid.de.vtt", "vid.ru.vtt", "vid.en.vtt"]),
            vec!["vid.en.vtt", "vid.ru.vtt", "vid.de.vtt"]
        );
        assert_eq!(
            ranked(&["vid.de-orig.vtt", "vid.en.vtt"]),
            vec!["vid.en.vtt", "vid.de-orig.vtt"]
        );
    }

    #[tokio::test]
    async fn commands_struct_wires_whisper() {
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            commands: CommandsConfig {
                transcribe: Some("cat {file}".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(tools.command("transcribe"), Some("cat {file}"));
        let file = audio_file("override.mp3", b"overridden transcript");
        let text = tools.transcribe(&file).await.unwrap();
        assert_eq!(text.trim(), "overridden transcript");
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn chunk_seconds_derive_from_chunk_mb() {
        let tools = Tools::resolve(&crate::config::ToolsConfig::default());
        assert_eq!(tools.stt_chunk_secs, 20 * 1024 * 1024 / 32_000);
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            stt: crate::config::SttConfig {
                chunk_mb: Some(10),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(tools.stt_chunk_secs, 10 * 1024 * 1024 / 32_000);
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            stt: crate::config::SttConfig {
                chunk_secs: Some(120),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(tools.stt_chunk_secs, 120);
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            stt: crate::config::SttConfig {
                chunk_mb: Some(10),
                chunk_secs: Some(600),
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(tools.stt_chunk_secs, 10 * 1024 * 1024 / 32_000);
    }

    fn audio_file(name: &str, bytes: &[u8]) -> PathBuf {
        let p = std::env::temp_dir().join(format!("mem2-stt-test-{}-{name}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn tools_with_stt(url: String) -> Tools {
        // SAFETY: only this test process reads/writes this variable.
        unsafe { std::env::set_var("MEM2_COLLECT_TEST_STT_KEY", "test-key-123") };
        Tools::resolve(&crate::config::ToolsConfig {
            stt: crate::config::SttConfig {
                url: Some(url),
                model: Some("test-model".to_string()),
                api_key_env: Some("MEM2_COLLECT_TEST_STT_KEY".to_string()),
                ..Default::default()
            },
            commands: CommandsConfig {
                transcribe: Some("cat {file}".to_string()),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    #[tokio::test]
    async fn stt_api_transcribes_via_multipart() {
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut headers = String::new();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0);
                }
                headers.push_str(&line);
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).await.unwrap();
            let payload = "{\"text\":\"hello from api\"}";
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            reader
                .get_mut()
                .write_all(response.as_bytes())
                .await
                .unwrap();
            reader.get_mut().flush().await.unwrap();
            (headers, String::from_utf8_lossy(&body).into_owned())
        });
        let url = format!("http://{addr}/audio/transcriptions");
        let tools = tools_with_stt(url);
        let file = audio_file("clip.mp3", b"fake audio bytes");
        let text = tools.transcribe(&file).await.unwrap();
        assert_eq!(text, "hello from api");
        let (headers, body) = server.await.unwrap();
        assert!(
            headers.to_ascii_lowercase().contains("bearer test-key-123"),
            "{headers}"
        );
        assert!(body.contains("fake audio bytes"), "{body}");
        assert!(body.contains("test-model"), "{body}");
        let _ = std::fs::remove_file(&file);
    }

    // The fake segmenter is a POSIX shell script; on Windows the STT
    // chunking path is exercised by the API-level test above instead.
    #[cfg(unix)]
    #[tokio::test]
    async fn stt_api_chunks_oversized_files() {
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
        // Splitter script: 26 MiB input -> 20 MiB + 6 MiB chunks.
        let script = std::env::temp_dir().join(format!("mem2-stt-split-{}", std::process::id()));
        std::fs::write(
            &script,
            "#!/bin/sh\ndd if=\"$1\" of=\"$2/$3-000.wav\" bs=1048576 count=20 status=none\ndd if=\"$1\" of=\"$2/$3-001.wav\" bs=1048576 skip=20 count=6 status=none\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut bodies = Vec::new();
            for (i, word) in ["one", "two"].iter().enumerate() {
                let (stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(stream);
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).await.unwrap();
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).await.unwrap();
                bodies.push(body.len());
                let payload = format!("{{\"text\":\"chunk-{word}\"}}");
                let _ = i;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
                reader.get_mut().flush().await.unwrap();
            }
            bodies
        });
        // SAFETY: only this test process reads/writes this variable.
        unsafe { std::env::set_var("MEM2_COLLECT_TEST_STT_KEY", "test-key-123") };
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            stt: crate::config::SttConfig {
                url: Some(format!("http://{addr}/audio/transcriptions")),
                api_key_env: Some("MEM2_COLLECT_TEST_STT_KEY".to_string()),
                ..Default::default()
            },
            commands: CommandsConfig {
                segment_audio: Some(format!(
                    "{} {{file}} {{dir}} {{stem}}",
                    script.to_string_lossy()
                )),
                ..Default::default()
            },
            ..Default::default()
        });
        let file = audio_file("big.mp3", &vec![b'a'; 26 * 1024 * 1024]);
        let text = tools.transcribe(&file).await.unwrap();
        assert_eq!(text, "chunk-one\nchunk-two");
        let bodies = server.await.unwrap();
        assert_eq!(bodies.len(), 2, "expected two chunk uploads: {bodies:?}");
        assert!(bodies.iter().all(|b| *b <= 25 * 1024 * 1024 + 1024 * 1024));
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(&script);
    }

    #[tokio::test]
    async fn stt_api_failure_falls_back_to_local_whisper() {
        let tools = tools_with_stt("http://127.0.0.1:1/audio/transcriptions".to_string());
        let file = audio_file("clip2.mp3", b"local transcript bytes");
        let text = tools.transcribe(&file).await.unwrap();
        assert_eq!(text.trim(), "local transcript bytes");
        let _ = std::fs::remove_file(&file);
    }

    // The fake renderer is a POSIX shell script; the {dir} substitution it
    // relies on is platform-independent logic.
    #[cfg(unix)]
    #[tokio::test]
    async fn ocr_pdf_renders_pages_into_the_temp_dir() {
        use std::os::unix::fs::PermissionsExt as _;
        // Renderer script: writes two "page images" into its {dir} argument.
        let script = std::env::temp_dir().join(format!("mem2-ocr-render-{}", std::process::id()));
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf 'page one text' > \"$2/page-001.png\"\nprintf 'page two text' > \"$2/page-002.png\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tools = Tools::resolve(&crate::config::ToolsConfig {
            commands: CommandsConfig {
                render_pdf_pages: Some(format!("{} {{file}} {{dir}}", script.to_string_lossy())),
                ocr_image: Some("cat {file}".to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        let file = audio_file("doc.pdf", b"%PDF fake");
        let text = tools.ocr_pdf(&file).await.unwrap();
        assert_eq!(text, "page one text\npage two text");
        // Pages went to the collector's temp dir, not beside the PDF.
        assert!(!file.parent().unwrap().join("page-001.png").exists());
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_file(&script);
    }
}
