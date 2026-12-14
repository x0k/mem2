//! YAML configuration for mem2-collect.
//!
//! One file describes the mem2 server to post to and every source to watch or
//! poll. Secrets are never required as literals: `${VAR}` in the server token
//! and IMAP password is expanded from the environment at load time, and the
//! `*_env` spellings read the variable directly. Both forms keep the config
//! file committable while the secret stays in the environment (systemd
//! `EnvironmentFile=`, a shell export, a secrets manager).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The whole collector configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where captures go. Defaults: `http://127.0.0.1:8799`, token from
    /// `MEM2_API_KEY`/`MEM2_TOKEN`.
    #[serde(default)]
    pub server: ServerConfig,
    /// Default poll interval for every source, in seconds (default 300).
    #[serde(default)]
    #[schemars(example = examples::interval_secs())]
    pub interval_secs: Option<u64>,
    /// Local state file: per-file hashes so unchanged files (and their
    /// OCR/Whisper runs) are skipped on later polls. Relative paths resolve
    /// against the config file's directory. Default:
    /// `<config-dir>/mem2-collect.state.json`.
    #[serde(default)]
    #[schemars(example = examples::state_file())]
    pub state_file: Option<PathBuf>,
    /// External text-extraction tools. Each is a command template; `{file}`,
    /// `{dir}` and `{stem}` are substituted per run. Nothing is
    /// auto-detected: a capability exists only when configured in the
    /// `commands` map.
    #[serde(default)]
    pub tools: ToolsConfig,
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    #[serde(default)]
    #[schemars(example = examples::server_url())]
    #[schemars(url)]
    pub url: Option<String>,
    /// Bearer token. `${VAR}` expands from the environment.
    #[serde(default)]
    #[schemars(example = examples::server_token())]
    pub token: Option<String>,
    /// Environment variable holding the bearer token (wins over `token`).
    #[serde(default)]
    #[schemars(example = examples::server_token_env())]
    pub token_env: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolsConfig {
    /// Below this many extracted characters a PDF is treated as a scan and
    /// OCR'd when an OCR tool is available (default 300).
    #[serde(default)]
    #[schemars(example = examples::ocr_below_chars())]
    pub ocr_below_chars: Option<usize>,

    /// `auto` (default): OCR only pages/documents with little embedded text.
    /// `force`: always OCR PDFs. `skip`: never OCR PDFs (images still OCR).
    #[serde(default)]
    #[schemars(example = examples::ocr_mode())]
    pub ocr_mode: Option<String>,

    /// Speech-to-text API (OpenAI-compatible `POST
    /// /audio/transcriptions`, multipart upload). Explicit opt-in only —
    /// never auto-detected from the environment. When `url` is set, tried
    /// before the local Whisper template; failures fall back to it.
    #[serde(default)]
    pub stt: SttConfig,
    /// Capability command templates, one optional field per task (see
    /// `CommandsConfig`). Absent field = capability unavailable.
    #[serde(default)]
    #[schemars(example = examples::commands())]
    pub commands: CommandsConfig,

    /// Preferred subtitle languages for YouTube transcript fetching, in
    /// preference order (base codes like `en`, `ru`; default
    /// `["en", "ru"]`). Among the tracks the `fetch_subtitles` command
    /// downloaded, an original-language track in a preferred language
    /// wins first, then translations into the preferred languages in
    /// this order, then anything else. An empty list means no
    /// preference (plain sorted order).
    #[serde(default = "default_subtitle_languages")]
    #[schemars(example = examples::subtitle_languages())]
    pub subtitle_languages: Vec<String>,
}

fn default_subtitle_languages() -> Vec<String> {
    vec!["en".to_string(), "ru".to_string()]
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SttConfig {
    /// Endpoint URL, e.g. `https://api.openai.com/v1/audio/transcriptions`.
    #[serde(default)]
    #[schemars(example = examples::stt_url())]
    #[schemars(url)]
    pub url: Option<String>,
    /// Model id (default `whisper-1`).
    #[serde(default)]
    #[schemars(example = examples::stt_model())]
    pub model: Option<String>,
    /// Environment variable holding the API key (default `OPENAI_API_KEY`).
    #[serde(default)]
    #[schemars(example = examples::stt_api_key_env())]
    pub api_key_env: Option<String>,
    #[serde(default)]
    #[schemars(example = examples::stt_language())]
    pub language: Option<String>,
    /// Chunk size cap in MiB when segmenting audio over the API upload
    /// limit (max 25). Combined with `chunk_secs`: the effective segment
    /// length is whichever cap hits first. With neither set, defaults
    /// to 20 MiB.
    #[serde(default)]
    #[schemars(example = examples::stt_chunk_mb())]
    #[schemars(range(min = 1, max = 25))]
    pub chunk_mb: Option<u64>,
    /// Chunk duration cap in seconds. Combined with `chunk_mb` by
    /// minimum; with neither set, defaults apply via `chunk_mb`.
    #[serde(default)]
    #[schemars(example = examples::stt_chunk_secs())]
    #[schemars(range(min = 1))]
    pub chunk_secs: Option<u64>,
}

/// Capability command templates: one optional command template per
/// extraction task, run without a shell with `{file}`/`{dir}`/`{stem}`
/// (and task-specific extras) substituted. Nothing is auto-detected:
/// an absent capability = feature unavailable. Field names are the
/// capability registry — unknown keys are rejected at parse
/// (`deny_unknown_fields`), replacing the former hand-validated
/// `BTreeMap<String, String>` key list. The YAML shape is unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CommandsConfig {
    /// Extract embedded text from a PDF (`pdftotext -layout {file} -`).
    pub extract_pdf_text: Option<String>,
    /// OCR one image (`tesseract {file} stdout`).
    pub ocr_image: Option<String>,
    /// OCR a whole PDF (`ocrmypdf --skip-text {file} {dir}/{stem}-ocr.pdf --sidecar {dir}/{stem}.txt`).
    pub ocr_pdf: Option<String>,
    /// Render PDF pages to images for OCR (`pdftoppm -png -r 250 {file} {dir}/page`).
    pub render_pdf_pages: Option<String>,
    /// Transcribe audio/video to text (local Whisper).
    pub transcribe: Option<String>,
    /// Fetch a video's published subtitles with yt-dlp.
    pub fetch_subtitles: Option<String>,
    /// Download a video's audio track with yt-dlp.
    pub download_audio: Option<String>,
    /// Extract a video's audio track with ffmpeg.
    pub extract_audio: Option<String>,
    /// Extract embedded subtitles from a local video file with ffmpeg.
    pub extract_subtitles: Option<String>,
    /// Split long audio for the STT API (`{secs}` = segment length).
    pub segment_audio: Option<String>,
    /// Strip a PDF password (`{password}` from the source's `pdf_passwords`).
    pub prepare_pdf: Option<String>,
    /// Per-run preprocessing hook: edits the temp copy in place.
    pub pre_extract: Option<String>,
    /// Post-capture hook (`{external_id}` substituted).
    pub post_capture: Option<String>,
}

impl CommandsConfig {
    /// The configured template for a capability by registry name (the
    /// field names above); `None` when unconfigured or unknown.
    pub fn get(&self, name: &str) -> Option<&str> {
        match name {
            "extract_pdf_text" => self.extract_pdf_text.as_deref(),
            "ocr_image" => self.ocr_image.as_deref(),
            "ocr_pdf" => self.ocr_pdf.as_deref(),
            "render_pdf_pages" => self.render_pdf_pages.as_deref(),
            "transcribe" => self.transcribe.as_deref(),
            "fetch_subtitles" => self.fetch_subtitles.as_deref(),
            "download_audio" => self.download_audio.as_deref(),
            "extract_audio" => self.extract_audio.as_deref(),
            "extract_subtitles" => self.extract_subtitles.as_deref(),
            "segment_audio" => self.segment_audio.as_deref(),
            "prepare_pdf" => self.prepare_pdf.as_deref(),
            "pre_extract" => self.pre_extract.as_deref(),
            "post_capture" => self.post_capture.as_deref(),
            _ => None,
        }
    }

    /// `(capability, template)` pairs for every configured field, in
    /// registry order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("extract_pdf_text", self.extract_pdf_text.as_deref()),
            ("ocr_image", self.ocr_image.as_deref()),
            ("ocr_pdf", self.ocr_pdf.as_deref()),
            ("render_pdf_pages", self.render_pdf_pages.as_deref()),
            ("transcribe", self.transcribe.as_deref()),
            ("fetch_subtitles", self.fetch_subtitles.as_deref()),
            ("download_audio", self.download_audio.as_deref()),
            ("extract_audio", self.extract_audio.as_deref()),
            ("extract_subtitles", self.extract_subtitles.as_deref()),
            ("segment_audio", self.segment_audio.as_deref()),
            ("prepare_pdf", self.prepare_pdf.as_deref()),
            ("pre_extract", self.pre_extract.as_deref()),
            ("post_capture", self.post_capture.as_deref()),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.map(|v| (name, v)))
    }

    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}

/// One consumption rule, modelled on Paperless-ngx consumption templates /
/// workflow triggers but kept deliberately small: matchers are ANDed, then
/// the actions (skip / title template / body affixes / source_type) apply.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RuleConfig {
    /// Glob against the source-relative path (`*` matches any characters,
    /// including `/`).
    #[serde(default)]
    #[schemars(example = examples::path_glob())]
    pub path_glob: Option<String>,
    #[serde(default)]
    #[schemars(example = examples::filename_glob())]
    pub filename_glob: Option<String>,
    /// File extensions (without dot, case-insensitive).
    #[serde(default)]
    #[schemars(example = examples::ext())]
    pub ext: Vec<String>,
    #[serde(default)]
    pub from_contains: Option<String>,
    #[serde(default)]
    pub subject_contains: Option<String>,
    #[serde(default)]
    pub content_contains: Option<String>,
    #[serde(default)]
    #[schemars(example = examples::content_regex())]
    pub content_regex: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip: bool,
    /// Title template; `{title}`, `{stem}`, `{filename}`, `{relpath}`,
    /// `{ext}` are substituted.
    #[serde(default)]
    #[schemars(example = examples::title_template())]
    pub title_template: Option<String>,
    #[serde(default)]
    #[schemars(example = examples::body_prefix())]
    pub body_prefix: Option<String>,
    #[serde(default)]
    pub body_suffix: Option<String>,
    /// One of `note`, `web`, `video`, `document`, `other`.
    #[serde(default)]
    #[schemars(example = examples::rule_source_type())]
    pub source_type: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Any mix of PDFs, EPUBs, DOCX, Markdown, text, HTML, chat exports,
    /// bookmark exports, images (OCR) and audio (Whisper) under `path`.
    Folder,
    /// A maildir tree (`<root>/{cur,new}/…` messages) or a folder of `.eml`.
    Maildir,
    /// An RSS/Atom/podcast feed at `url` (or a local feed file at `path`).
    Rss,
    /// An IMAP mailbox polled by UID.
    Imap,
    /// A YouTube Takeout watch-history export: a `watch-history.json`/`.html`
    /// file, or a directory containing them (e.g. the Takeout folder).
    YoutubeTakeout,
    /// A YouTube channel's uploads via the Data API v3 (`channel_id`,
    /// `api_key_env`). The Data API has no watch-history endpoint; history
    /// comes from Takeout above.
    YoutubeApi,
}

/// What a YouTube source does when a requested transcript (published
/// subtitles and/or audio transcription) cannot be obtained. See
/// `SourceConfig::on_transcript_error`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptErrorPolicy {
    /// Skip the entry without recording it in state, so the next
    /// poll/import retries it (a metadata-only entry recorded now
    /// would never be re-captured with its transcript).
    #[default]
    Fail,
    /// Capture a metadata-only entry anyway (the pre-option behavior).
    Fallback,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Maildir => "maildir",
            Self::Rss => "rss",
            Self::Imap => "imap",
            Self::YoutubeTakeout => "youtube_takeout",
            Self::YoutubeApi => "youtube_api",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    /// Label used in logs and as the `external_id` namespace. Defaults to
    /// `<type>-<n>`.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub kind: SourceKind,
    /// Local directory (folder/maildir) or local feed file (rss).
    #[serde(default)]
    #[schemars(example = examples::source_path())]
    pub path: Option<PathBuf>,
    /// Feed URL (rss).
    #[serde(default)]
    #[schemars(example = examples::source_url())]
    #[schemars(url)]
    pub url: Option<String>,
    /// IMAP host. `tls: false` for a plaintext 143-style server.
    #[serde(default)]
    #[schemars(example = examples::host())]
    pub host: Option<String>,
    #[serde(default)]
    #[schemars(example = examples::port())]
    #[schemars(range(min = 1, max = 65535))]
    pub port: Option<u16>,
    #[serde(default)]
    pub tls: Option<bool>,
    #[serde(default)]
    #[schemars(example = examples::username())]
    pub username: Option<String>,
    /// `${VAR}` expands from the environment.
    #[serde(default)]
    pub password: Option<String>,
    /// Environment variable holding the IMAP password (wins over `password`).
    #[serde(default)]
    pub password_env: Option<String>,
    /// IMAP mailbox name, default `INBOX`.
    #[serde(default)]
    #[schemars(example = examples::mailbox())]
    pub mailbox: Option<String>,
    /// Recurse into subdirectories (default true; maildir discovery is
    /// structural and ignores this).
    #[serde(default)]
    pub recursive: Option<bool>,
    /// Per-source poll interval in seconds; overrides the global one.
    #[serde(default)]
    #[schemars(example = examples::source_interval_secs())]
    pub interval_secs: Option<u64>,
    /// IMAP: newest messages to import on the first poll and the most to
    /// import per poll afterwards (default 50).
    #[serde(default)]
    #[schemars(example = examples::max_per_poll())]
    pub max_per_poll: Option<usize>,
    /// RSS: fetch the article page for each new item instead of keeping the
    /// feed's own (often truncated) summary (default false).
    #[serde(default)]
    pub fetch_article: Option<bool>,
    /// RSS/podcast: when an episode has no published transcript, download
    /// its audio enclosure and transcribe it locally (default false).
    /// Folder audio transcribes whenever a Whisper tool is configured.
    #[serde(default)]
    pub transcribe: Option<bool>,
    /// YouTube (Takeout/API): also fetch each video's published subtitles
    /// with the configured yt-dlp tool (default false; history imports as
    /// metadata only, which is usually all a history import needs). Which
    /// subtitle tracks are downloaded is the yt-dlp command's business
    /// (`--sub-langs` in `tools.commands.fetch_subtitles`); the fetch runs
    /// with `--ignore-errors` appended so one failing language (missing
    /// track, HTTP 429) does not abort the remaining downloads, and among
    /// the downloaded tracks the winner is picked by
    /// `tools.subtitle_languages` (original track in a preferred language
    /// first, then translations in preference order).
    #[serde(default)]
    pub fetch_transcripts: Option<bool>,
    /// YouTube: what to do when a requested transcript cannot be obtained
    /// (subtitles fetch failed/empty and no enabled transcription
    /// fallback produced text): `fail` (default) skips the entry without
    /// recording it, so the next poll/import retries it; `fallback`
    /// captures a metadata-only entry anyway. Only applies when
    /// `fetch_transcripts` and/or `transcribe` is set and the
    /// corresponding tool is configured.
    #[serde(default)]
    pub on_transcript_error: Option<TranscriptErrorPolicy>,
    /// YouTube Data API: channel id (`UC…`) whose uploads to poll.
    #[serde(default)]
    #[schemars(example = examples::channel_id())]
    pub channel_id: Option<String>,
    /// Environment variable holding a YouTube Data API v3 key.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Resolved at load from `api_key_env` (never serialized from config).
    #[serde(skip)]
    pub api_key: Option<String>,
    /// Consumption rules applied to this source's documents (see
    /// `RuleConfig`). Rules are evaluated in order; the first matching
    /// `skip` drops the document.
    #[serde(default)]
    pub rules: Vec<RuleConfig>,
    /// Per-source pre-extract hook (temp copy), overrides `tools.commands.pre_extract`.
    #[serde(default)]
    pub pre_extract: Option<String>,
    /// Per-source post-capture hook, overrides `tools.commands.post_capture`.
    #[serde(default)]
    pub post_capture: Option<String>,
    /// Folder sources: `external_id` prefix namespace (default `file`).
    /// Vaults use `vault` so renames keep note identity semantics explicit.
    #[serde(default)]
    #[schemars(example = examples::id_prefix())]
    pub id_prefix: Option<String>,
    /// PDF passwords by glob: entries whose glob matches the file's
    /// source-relative path (folder) or attachment filename (mail) are
    /// tried in key order when a PDF is encrypted.
    #[serde(default)]
    #[schemars(example = examples::source_pdf_passwords())]
    pub pdf_passwords: BTreeMap<String, String>,
}

impl SourceConfig {
    pub fn name(&self, index: usize) -> String {
        match &self.name {
            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
            _ => format!("{}-{}", self.kind.as_str(), index + 1),
        }
    }

    pub fn interval(&self, global: Option<u64>) -> std::time::Duration {
        let secs = self.interval_secs.or(global).unwrap_or(300).max(5);
        std::time::Duration::from_secs(secs)
    }

    pub fn recursive(&self) -> bool {
        self.recursive.unwrap_or(true)
    }

    /// The local-path problem validation would reject this source for —
    /// a missing required `path`, or one that does not exist / is not a
    /// directory or file as the kind requires — or `None` when its local
    /// paths are fine. Remote kinds (IMAP, YouTube API) have no local
    /// path to check. Shared by full validation (`validate_inner`, which
    /// also rewrites the path absolute on success) and tolerant previews
    /// (the GUI Sources cards, which report the error without failing).
    pub fn local_path_error(&self, base_dir: &Path) -> Option<String> {
        let resolve = |p: &Path| resolve_under(base_dir, &expand_home(p));
        match self.kind {
            SourceKind::Folder | SourceKind::Maildir => match &self.path {
                Some(p) => {
                    let resolved = resolve(p);
                    (!resolved.is_dir())
                        .then(|| format!("`path` {} is not a directory", resolved.display()))
                }
                None => Some("`path` is required".to_string()),
            },
            SourceKind::Rss => match &self.path {
                Some(p) => {
                    let resolved = resolve(p);
                    (!resolved.is_file())
                        .then(|| format!("`path` {} is not a file", resolved.display()))
                }
                None if self.url.is_none() => {
                    Some("one of `url` or `path` (a local feed file) is required".to_string())
                }
                None => None,
            },
            SourceKind::YoutubeTakeout => match &self.path {
                Some(p) => {
                    let resolved = resolve(p);
                    (!resolved.exists())
                        .then(|| format!("`path` {} does not exist", resolved.display()))
                }
                None => Some("`path` is required (a watch-history file or its folder)".to_string()),
            },
            SourceKind::YoutubeApi | SourceKind::Imap => None,
        }
    }

    /// Passwords whose glob matches `path`, in key order.
    pub fn pdf_passwords_for(&self, path: &str) -> Vec<String> {
        self.pdf_passwords
            .iter()
            .filter(|(glob, _)| crate::text::glob_match(glob, path))
            .map(|(_, password)| password.clone())
            .collect()
    }

    /// Fingerprint of everything that changes what a captured document
    /// looks like (rules, hooks, OCR mode). Mixed into state hashes so
    /// editing the config re-extracts instead of being masked by an
    /// unchanged-content skip. Empty when the source is plain.
    pub fn state_fingerprint(&self, tools: &ToolsConfig) -> String {
        use sha2::{Digest as _, Sha256};
        if self.rules.is_empty()
            && self.pre_extract.is_none()
            && self.post_capture.is_none()
            && self.pdf_passwords.is_empty()
            && tools.ocr_mode.is_none()
            && tools.commands.is_empty()
        {
            return String::new();
        }
        let mut hasher = Sha256::new();
        hasher.update(
            serde_json::to_string(&self.rules)
                .unwrap_or_default()
                .as_bytes(),
        );
        hasher.update(self.pre_extract.as_deref().unwrap_or("").as_bytes());
        hasher.update(self.post_capture.as_deref().unwrap_or("").as_bytes());
        hasher.update(tools.ocr_mode.as_deref().unwrap_or("").as_bytes());
        // Project to the pre-struct map shape so fingerprints (and the
        // re-extraction they gate) are unchanged by the concrete type.
        let commands_map: BTreeMap<&str, &str> = tools.commands.iter().collect();
        hasher.update(
            serde_json::to_string(&commands_map)
                .unwrap_or_default()
                .as_bytes(),
        );
        hasher.update(
            serde_json::to_string(&self.pdf_passwords)
                .unwrap_or_default()
                .as_bytes(),
        );
        hex::encode(hasher.finalize())
    }
}

/// A validated, ready-to-run configuration.
#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub server_url: String,
    pub token: String,
    /// Directory the config file lives in; relative `path:`/`state_file:`
    /// values resolve against it, not the process working directory, so a
    /// systemd unit (working directory `/`) still finds its sources.
    pub base_dir: PathBuf,
    pub state_path: PathBuf,
}

impl Config {
    pub fn load(path: &Path) -> Result<Loaded> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read collector config {}", path.display()))?;
        Self::load_from_str(&text, path)
    }

    /// Parse YAML without resolving secrets or validating paths: the raw
    /// `*_env` names and `${VAR}` references stay as written. For editors
    /// (a GUI form) that need the config structure before any secret env
    /// var exists on the machine.
    pub fn parse_unresolved(text: &str) -> Result<Config> {
        serde_yaml_ng::from_str(text).context("parse collector config as YAML")
    }

    /// Validate like [`Config::load`] but without requiring secret env
    /// vars to be set: structural errors (unknown fields are already
    /// rejected at parse, missing paths, duplicate names, bad regexes,
    /// folder sources without rules) still fail; `*_env` references are
    /// only checked for presence. Paths are rewritten absolute, as in
    /// `load`. Relative paths resolve against `base_dir`.
    pub fn validate_for_edit(&mut self, base_dir: &Path) -> Result<()> {
        validate_inner(self, base_dir, false)
    }

    /// A copy safe to write back to disk: resolved secret values that
    /// `load`/`validate` injected (`server.token`, IMAP `password`,
    /// YouTube `api_key`) are stripped to their `*_env` reference, or to
    /// a literal `${VAR}` reference when that is what the file held.
    /// Literal secrets a user wrote into the YAML themselves
    /// (`pdf_passwords`, a literal `token`/`password` with no env
    /// spelling) are the user's own file content and are preserved —
    /// except a resolved token/password, which is indistinguishable
    /// from a literal after load and is therefore dropped (the config
    /// stays committable via `token_env`/`password_env`).
    pub fn saveable(&self) -> Config {
        let mut out = self.clone();
        out.server.token = strip_resolved_secret(&out.server.token, &out.server.token_env);
        for src in &mut out.sources {
            src.password = strip_resolved_secret(&src.password, &src.password_env);
            src.api_key = None;
        }
        out
    }

    /// Serialize the [`Config::saveable`] view as YAML, omitting nulls
    /// and empty collections so the output resembles a hand-written
    /// config. Comments and key order of an existing file are *not*
    /// preserved (serde round-trip) — a GUI must keep a raw-text editor
    /// for users who care.
    pub fn to_yaml(&self) -> Result<String> {
        let mut value = serde_json::to_value(self.saveable()).context("serialize config")?;
        strip_nulls_and_empty(&mut value);
        serde_yaml_ng::to_string(&value).context("render config as YAML")
    }

    /// Load and fully resolve (secrets included) from config text;
    /// `path` is used only to resolve relative paths and name errors.
    pub fn load_from_str(text: &str, path: &Path) -> Result<Loaded> {
        let config: Config = serde_yaml_ng::from_str(text)
            .with_context(|| format!("parse {} as YAML", path.display()))?;
        let base_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        config.resolve(&base_dir)
    }

    /// Resolve only the server connection (URL + bearer token: env name,
    /// literal, keyring, then `MEM2_API_KEY`/`MEM2_TOKEN`), without
    /// validating sources. For read-only clients of the server (the GUI
    /// search/document proxy) that must keep working when a collector
    /// source is temporarily invalid — e.g. its folder was moved. The
    /// resolved token is also stored back into `server.token`, as
    /// [`Config::resolve`] has always done.
    pub fn resolve_server_connection(&mut self) -> Result<(String, String)> {
        let server_url = env_nonempty("MEM2_URL")
            .or_else(|| self.server.url.clone().filter(|u| !u.trim().is_empty()))
            .unwrap_or_else(|| "http://127.0.0.1:8799".to_string())
            .trim_end_matches('/')
            .to_string();

        let raw_token = match &self.server.token_env {
            Some(var) => match read_env_secret(var, "server.token_env") {
                Ok(v) => Some(v),
                Err(e) => {
                    // A keyring key or the standard env fallback wins over
                    // a stale env-var name in the config (e.g. the GUI
                    // stored a keyring key but the token_env-clearing save
                    // was discarded). Only surface the missing-variable
                    // error when no fallback exists.
                    let has_fallback = keyring_token().is_some()
                        || env_nonempty("MEM2_API_KEY").is_some()
                        || env_nonempty("MEM2_TOKEN").is_some();
                    if has_fallback {
                        None
                    } else {
                        return Err(e);
                    }
                }
            },
            None => self.server.token.clone(),
        };
        let token = match raw_token {
            Some(t) => expand_env(&t)
                .with_context(|| "expand server.token (${VAR} from the environment)")?,
            // Keyring before the env fallbacks: a key stored at runtime
            // (GUI Settings) applies to the next load — every check/run
            // re-loads — with no restart and no exported variable.
            None => keyring_token()
                .or_else(|| env_nonempty("MEM2_API_KEY"))
                .or_else(|| env_nonempty("MEM2_TOKEN"))
                .context(
                    "no mem2 API key: set server.token / server.token_env in the config, \
                     store one in the OS keyring (GUI Settings), or set MEM2_API_KEY \
                     in the environment",
                )?,
        };
        if token.trim().is_empty() {
            bail!("mem2 API key is empty (server.token / token_env resolved to nothing)");
        }
        self.server.token = Some(token.clone());
        Ok((server_url, token))
    }

    /// Fully resolve a parsed config: server URL + API token (env name,
    /// literal, keyring, then `MEM2_API_KEY`/`MEM2_TOKEN`), then validate
    /// with secrets required. `load_from_str` is parse + this; the GUI
    /// draft check calls this directly on the already-parsed draft so
    /// restored literal secrets survive (a saveable-YAML round-trip
    /// would strip them).
    pub fn resolve(mut self, base_dir: &Path) -> Result<Loaded> {
        let (server_url, token) = self.resolve_server_connection()?;

        validate_inner(&mut self, base_dir, true)?;

        let state_path = match &self.state_file {
            Some(p) => resolve_under(base_dir, p),
            None => base_dir.join("mem2-collect.state.json"),
        };

        Ok(Loaded {
            config: self,
            server_url,
            token,
            base_dir: base_dir.to_path_buf(),
            state_path,
        })
    }
}

mod examples {
    pub fn interval_secs() -> u64 {
        300
    }
    pub fn state_file() -> &'static str {
        "./mem2-collect.state.json"
    }
    pub fn server_url() -> &'static str {
        "http://127.0.0.1:8799"
    }
    pub fn server_token() -> &'static str {
        "${MEM2_API_KEY}"
    }
    pub fn server_token_env() -> &'static str {
        "MEM2_API_KEY"
    }
    pub fn stt_url() -> &'static str {
        "https://api.openai.com/v1/audio/transcriptions"
    }
    pub fn stt_model() -> &'static str {
        "whisper-1"
    }
    pub fn stt_api_key_env() -> &'static str {
        "OPENAI_API_KEY"
    }
    pub fn stt_chunk_mb() -> u64 {
        20
    }
    pub fn stt_chunk_secs() -> u64 {
        600
    }
    pub fn source_path() -> &'static str {
        "~/Documents/MyVault"
    }
    pub fn source_url() -> &'static str {
        "https://example.org/feed.xml"
    }
    pub fn host() -> &'static str {
        "imap.example.org"
    }
    pub fn port() -> u16 {
        993
    }
    pub fn username() -> &'static str {
        "you@example.org"
    }
    pub fn mailbox() -> &'static str {
        "INBOX"
    }
    pub fn source_interval_secs() -> u64 {
        3600
    }
    pub fn max_per_poll() -> usize {
        50
    }
    pub fn channel_id() -> &'static str {
        "UCxxxxxxxxxxxxxxxxxxxxxx"
    }
    pub fn id_prefix() -> &'static str {
        "vault"
    }
    pub fn path_glob() -> &'static str {
        "junk/**"
    }
    pub fn filename_glob() -> &'static str {
        "*.md"
    }
    pub fn ext() -> Vec<&'static str> {
        vec!["md"]
    }
    pub fn title_template() -> &'static str {
        "Doc: {title}"
    }
    pub fn body_prefix() -> &'static str {
        "Scanned document."
    }
    pub fn content_regex() -> &'static str {
        "invoice|receipt"
    }
    pub fn rule_source_type() -> &'static str {
        "note"
    }
    pub fn ocr_below_chars() -> usize {
        300
    }
    pub fn ocr_mode() -> &'static str {
        "auto"
    }
    pub fn source_pdf_passwords() -> serde_json::Value {
        serde_json::json!({"bank/*.pdf": "hunter2"})
    }
    pub fn stt_language() -> &'static str {
        "en"
    }
    pub fn commands() -> serde_json::Value {
        serde_json::json!({"transcribe": "faster-whisper {file}"})
    }
    pub fn subtitle_languages() -> Vec<String> {
        vec!["en".to_string(), "ru".to_string()]
    }
}

/// JSON Schema for the collector config, for editor validation and
/// completion (`mem2-collect --print-schema`). Every object schema gets
/// `additionalProperties: false`, matching the strict deserialization.
pub fn json_schema() -> Result<String> {
    let schema = schemars::schema_for!(Config);
    let mut value = serde_json::to_value(&schema).context("serialize config JSON schema")?;
    close_objects(&mut value);
    let mut out = serde_json::to_string_pretty(&value).context("render config JSON schema")?;
    out.push('\n');
    Ok(out)
}

fn close_objects(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            if map.contains_key("properties") && !map.contains_key("additionalProperties") {
                map.insert(
                    "additionalProperties".to_string(),
                    serde_json::Value::Bool(false),
                );
            }
            for child in map.values_mut() {
                close_objects(child);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                close_objects(item);
            }
        }
        _ => {}
    }
}

/// A resolved secret collapses to its env reference: nothing when an
/// `*_env` spelling exists, the literal `${VAR}` text when the file
/// itself held only a reference, otherwise nothing (a post-load literal
/// is a resolved secret value and must not be written back).
fn strip_resolved_secret(value: &Option<String>, env_name: &Option<String>) -> Option<String> {
    if env_name.is_some() {
        return None;
    }
    value.as_ref().filter(|v| v.contains("${")).cloned()
}

fn strip_nulls_and_empty(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| {
                !v.is_null()
                    && !(v.as_array().is_some_and(|a| a.is_empty()))
                    && !(v.as_object().is_some_and(|o| o.is_empty()))
            });
            for child in map.values_mut() {
                strip_nulls_and_empty(child);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                strip_nulls_and_empty(item);
            }
        }
        _ => {}
    }
}

fn validate_inner(config: &mut Config, base_dir: &Path, resolve_secrets: bool) -> Result<()> {
    if let Some(mb) = config.tools.stt.chunk_mb
        && (mb == 0 || mb > 25)
    {
        bail!("tools.stt.chunk_mb must be between 1 and 25 (the STT upload limit)");
    }
    if config.tools.stt.chunk_secs == Some(0) {
        bail!("tools.stt.chunk_secs must be at least 1");
    }
    if let Some(url) = &config.tools.stt.url
        && !(url.starts_with("http://") || url.starts_with("https://"))
    {
        bail!("tools.stt.url {url:?} must be an http(s) URL");
    }
    if let Some(mode) = &config.tools.ocr_mode
        && !matches!(
            mode.to_ascii_lowercase().as_str(),
            "auto" | "force" | "skip"
        )
    {
        bail!("tools.ocr_mode {mode:?} is not one of: auto, force, skip");
    }
    let mut names: HashSet<String> = HashSet::new();
    for (i, src) in config.sources.iter_mut().enumerate() {
        let name = src.name(i);
        if !names.insert(name.clone()) {
            bail!("duplicate source name {name:?}: source names must be unique");
        }
        let bad = |msg: &str| anyhow::anyhow!("source {name:?}: {msg}");
        for rule in &src.rules {
            if let Some(st) = &rule.source_type
                && !matches!(
                    st.trim().to_ascii_lowercase().as_str(),
                    "note" | "web" | "video" | "document" | "other"
                )
            {
                return Err(bad(&format!(
                    "rule source_type {st:?} is not one of: note, web, video, document, other"
                )));
            }
            if let Some(re) = &rule.content_regex {
                regex::Regex::new(re)
                    .map_err(|e| bad(&format!("rule content_regex is invalid: {e}")))?;
            }
        }
        for glob in src.pdf_passwords.keys() {
            if glob.trim().is_empty() {
                return Err(bad("pdf_passwords glob keys must not be empty"));
            }
        }
        match src.kind {
            SourceKind::Folder | SourceKind::Maildir => {
                if let Some(err) = src.local_path_error(base_dir) {
                    return Err(bad(&err));
                }
                let path = src.path.as_ref().expect("checked by local_path_error");
                src.path = Some(resolve_under(base_dir, &expand_home(path)));
            }
            SourceKind::Rss => {
                if let Some(err) = src.local_path_error(base_dir) {
                    return Err(bad(&err));
                }
                if let Some(p) = &src.path {
                    src.path = Some(resolve_under(base_dir, &expand_home(p)));
                }
            }
            SourceKind::YoutubeTakeout => {
                if let Some(err) = src.local_path_error(base_dir) {
                    return Err(bad(&err));
                }
                let path = src.path.as_ref().expect("checked by local_path_error");
                src.path = Some(resolve_under(base_dir, &expand_home(path)));
            }
            SourceKind::YoutubeApi => {
                if src.channel_id.is_none() {
                    return Err(bad("`channel_id` is required"));
                }
                if src.api_key_env.is_none() {
                    return Err(bad("`api_key_env` is required (a YouTube Data API v3 key)"));
                }
                if resolve_secrets {
                    let var = src.api_key_env.as_deref().expect("checked above");
                    let key = read_env_secret(var, "api_key_env")
                        .with_context(|| format!("source {name:?}"))?;
                    src.api_key = Some(key);
                }
            }
            SourceKind::Imap => {
                if src.host.is_none() || src.username.is_none() {
                    return Err(bad("`host` and `username` are required"));
                }
                if src.password.is_none() && src.password_env.is_none() {
                    return Err(bad(
                        "`password` or `password_env` is required (prefer password_env)",
                    ));
                }
                if src.port.is_none() {
                    src.port = Some(if src.tls.unwrap_or(true) { 993 } else { 143 });
                }
                if resolve_secrets {
                    if let Some(pw) = &src.password {
                        let expanded = expand_env(pw)
                            .with_context(|| format!("source {name:?}: expand password"))?;
                        src.password = Some(expanded);
                    }
                    if let Some(var) = &src.password_env {
                        let pw = read_env_secret(var, "password_env")
                            .with_context(|| format!("source {name:?}"))?;
                        src.password = Some(pw);
                    }
                }
            }
        }
        // Folder scope comes from rules only: a folder with no rules
        // would import nothing, which is always a mistake.
        if src.kind == SourceKind::Folder && src.rules.is_empty() {
            return Err(bad(
                "no rules: define at least one rule (e.g. `filename_glob: \"*.md\"`, \
                 or `path_glob: \"*\"` for everything under `path`) declaring which \
                 files to import — folder sources import nothing by default",
            ));
        }
    }
    Ok(())
}

/// This machine's name as the first `external_id` segment for collected
/// files (`{machine}:{prefix}:{source}:{relpath}`), so two machines
/// collecting same-named sources never collide on the server. Sanitized
/// to `[a-z0-9-]` (lowercase, other runs collapsed to `-`, trimmed);
/// "unknown" when the hostname cannot be read.
pub fn local_machine_name() -> String {
    sanitize_machine_name(
        &hostname::get()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

fn sanitize_machine_name(raw: &str) -> String {
    let lowered = raw.trim().to_ascii_lowercase();
    let mut out = String::with_capacity(lowered.len());
    for c in lowered.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolve `p` against `base` when relative; `~/` (`~\` on Windows)
/// expands against the user's home directory.
fn resolve_under(base: &Path, p: &Path) -> PathBuf {
    let p = expand_home(p);
    if p.is_absolute() { p } else { base.join(p) }
}

/// The user's home directory: `$HOME` on Unix; on Windows the logon
/// session carries `USERPROFILE` (and `HOMEDRIVE`+`HOMEPATH` as a
/// fallback), not `HOME`, unless Git Bash/MSYS2 set it.
pub fn home_dir() -> Option<PathBuf> {
    for var in ["HOME", "USERPROFILE"] {
        if let Some(v) = std::env::var_os(var)
            && !v.is_empty()
        {
            return Some(PathBuf::from(v));
        }
    }
    let drive = std::env::var_os("HOMEDRIVE")?;
    let path = std::env::var_os("HOMEPATH")?;
    if drive.is_empty() || path.is_empty() {
        return None;
    }
    Some(PathBuf::from(format!(
        "{}{}",
        drive.to_string_lossy(),
        path.to_string_lossy()
    )))
}

pub fn expand_home(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    for prefix in ["~/", "~\\"] {
        if let Some(rest) = s.strip_prefix(prefix)
            && let Some(home) = home_dir()
        {
            return home.join(rest);
        }
    }
    if s == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    p.to_path_buf()
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn read_env_secret(var: &str, field: &str) -> Result<String> {
    let v = std::env::var(var).map_err(|_| {
        anyhow::anyhow!("{field} names ${var}, which is not set in the environment")
    })?;
    if v.trim().is_empty() {
        bail!("{field} names ${var}, which is set but empty");
    }
    Ok(v)
}

/// OS-keyring location of the GUI-stored server API key. One entry per
/// machine: the GUI and the standalone daemon share a single server
/// config per installation, so a fixed account is enough.
pub const KEYRING_SERVICE: &str = "mem2-collect";
pub const KEYRING_ACCOUNT: &str = "server-api-key";

/// The keyring-stored API key, if any. Best-effort: `None` when no entry
/// exists or no secret service is reachable (headless/CI), so loads keep
/// working via `token_env`/literal/env exactly as before.
pub fn keyring_token() -> Option<String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT).ok()?;
    entry.get_password().ok().filter(|v| !v.trim().is_empty())
}

pub fn keyring_has_token() -> bool {
    keyring_token().is_some()
}

pub fn keyring_set_token(value: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)?;
    entry.set_password(value)?;
    Ok(())
}

pub fn keyring_delete_token() -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Expand `${VAR}` references. An unset variable is an error rather than an
/// empty substitution: a silently empty token would fail later with a
/// misleading 401.
pub fn expand_env(s: &str) -> Result<String> {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            match s[i + 2..].find('}') {
                Some(end) => {
                    let var = &s[i + 2..i + 2 + end];
                    let val = std::env::var(var)
                        .map_err(|_| anyhow::anyhow!("${{{var}}} is not set in the environment"))?;
                    out.push_str(&val);
                    i += 2 + end + 1;
                }
                None => bail!("unterminated ${{…}} reference in {s:?}"),
            }
        } else {
            let ch_len = utf8_len(bytes[i]);
            out.push_str(&s[i..i + ch_len]);
            i += ch_len;
        }
    }
    Ok(out)
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >= 0xF0 {
        4
    } else if first >= 0xE0 {
        3
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn committed_schema_matches_generated() {
        // Windows checkouts may carry CRLF (autocrlf); the generated schema
        // always uses LF, so normalize before comparing.
        let committed = include_str!("../collector.schema.json").replace("\r\n", "\n");
        assert_eq!(committed, json_schema().unwrap());
    }

    #[test]
    fn expands_env_references() {
        // SAFETY: tests run in one process; no other thread reads this var.
        unsafe { std::env::set_var("MEM2_COLLECT_TEST_KEY", "s3cret") }
        assert_eq!(
            expand_env("Bearer ${MEM2_COLLECT_TEST_KEY}").unwrap(),
            "Bearer s3cret"
        );
        assert_eq!(expand_env("no refs $here").unwrap(), "no refs $here");
        assert!(expand_env("${MEM2_COLLECT_UNSET_VAR_XYZ}").is_err());
    }

    #[test]
    fn token_env_unset_errors_without_fallback_and_falls_back_with_one() {
        let text = "server:\n  url: http://127.0.0.1:8799\n  token_env: MEM2_COLLECT_UNSET_VAR_XYZ\nsources: []\n";
        // SAFETY: tests run in one process and no other test reads
        // MEM2_API_KEY; both phases run here sequentially.
        unsafe { std::env::remove_var("MEM2_API_KEY") };
        unsafe { std::env::remove_var("MEM2_TOKEN") };
        if keyring_token().is_none() {
            let err = Config::load_from_str(text, Path::new("collect.yaml")).unwrap_err();
            assert!(
                format!("{err:#}").contains("MEM2_COLLECT_UNSET_VAR_XYZ"),
                "{err:#}"
            );
        }
        unsafe { std::env::set_var("MEM2_API_KEY", "fallback-secret") };
        let loaded = Config::load_from_str(text, Path::new("collect.yaml")).unwrap();
        assert_eq!(loaded.token, "fallback-secret");
        unsafe { std::env::remove_var("MEM2_API_KEY") };
    }

    fn write_config(dir: &Path, extra: &str) -> PathBuf {
        let p = dir.join("collect.yaml");
        std::fs::write(
            &p,
            format!(
                "server:\n  url: http://127.0.0.1:8799\n  token: test-token-123456\nsources:\n{extra}"
            ),
        )
        .unwrap();
        p
    }

    #[test]
    fn loads_a_folder_source() {
        let dir = tempfile_dir();
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - name: vault\n    type: folder\n    path: {}\n    id_prefix: vault\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n      - filename_glob: \"*.markdown\"\n        source_type: note\n",
                dir.join("vault").display()
            ),
        );
        let loaded = Config::load(&cfg_path).unwrap();
        assert_eq!(loaded.config.sources.len(), 1);
        let src = &loaded.config.sources[0];
        assert_eq!(src.kind, SourceKind::Folder);
        assert_eq!(src.rules.len(), 2);
        assert_eq!(src.rules[0].filename_glob.as_deref(), Some("*.md"));
        assert_eq!(src.rules[1].filename_glob.as_deref(), Some("*.markdown"));
        assert_eq!(src.rules[0].source_type.as_deref(), Some("note"));
        assert_eq!(src.id_prefix.as_deref(), Some("vault"));
        assert_eq!(loaded.server_url, "http://127.0.0.1:8799");
        assert_eq!(loaded.token, "test-token-123456");
        assert_eq!(loaded.state_path, dir.join("mem2-collect.state.json"));
        cleanup(&dir);
    }

    #[test]
    fn rejects_unknown_fields_and_missing_paths() {
        let dir = tempfile_dir();
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    bogus: 1\n",
                dir.display()
            ),
        );
        assert!(Config::load(&cfg_path).is_err(), "typo'd key must fail");

        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n",
                dir.join("does-not-exist").display()
            ),
        );
        let err = Config::load(&cfg_path).unwrap_err();
        assert!(format!("{err:#}").contains("not a directory"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn duplicate_source_names_are_rejected() {
        let dir = tempfile_dir();
        let body = format!(
            "  - name: same\n    type: folder\n    path: {0}\n    rules: [{{path_glob: \"*\"}}]\n  - name: same\n    type: folder\n    path: {0}\n    rules: [{{path_glob: \"*\"}}]\n",
            dir.display()
        );
        let cfg_path = write_config(&dir, &body);
        let err = Config::load(&cfg_path).unwrap_err();
        assert!(format!("{err:#}").contains("duplicate"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn rules_are_validated() {
        let dir = tempfile_dir();
        std::fs::create_dir_all(dir.join("inbox")).unwrap();
        let good = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    rules:\n      - filename_glob: \"*.pdf\"\n        title_template: \"Doc: {{title}}\"\n        content_regex: \"invoice|receipt\"\n",
                dir.join("inbox").display()
            ),
        );
        let loaded = Config::load(&good).unwrap();
        assert_eq!(loaded.config.sources[0].rules.len(), 1);

        let bad_type = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    rules:\n      - source_type: tweet\n",
                dir.join("inbox").display()
            ),
        );
        let err = Config::load(&bad_type).unwrap_err();
        assert!(format!("{err:#}").contains("source_type"), "{err:#}");

        let bad_regex = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    rules:\n      - content_regex: \"[unclosed\"\n",
                dir.join("inbox").display()
            ),
        );
        let err = Config::load(&bad_regex).unwrap_err();
        assert!(format!("{err:#}").contains("content_regex"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn folder_without_rules_is_rejected() {
        let dir = tempfile_dir();
        std::fs::create_dir_all(dir.join("inbox")).unwrap();
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n",
                dir.join("inbox").display()
            ),
        );
        let err = Config::load(&cfg_path).unwrap_err();
        assert!(format!("{err:#}").contains("no rules"), "{err:#}");

        // Any rule defines scope for its matches; others are ignored.
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    rules:\n      - filename_glob: \"*.pdf\"\n        title_template: \"Doc\"\n",
                dir.join("inbox").display()
            ),
        );
        assert!(Config::load(&cfg_path).is_ok());
        cleanup(&dir);
    }

    #[test]
    fn unknown_extensions_field_is_rejected() {
        let dir = tempfile_dir();
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    extensions: [md]\n",
                dir.display()
            ),
        );
        let err = Config::load(&cfg_path).unwrap_err();
        assert!(format!("{err:#}").contains("extensions"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn pdf_passwords_match_by_glob() {
        let src: SourceConfig = serde_yaml_ng::from_str(
            "type: folder\npath: /tmp\npdf_passwords:\n  \"bank/*.pdf\": hunter2\n  \"**/*.pdf\": fallback\n",
        )
        .unwrap();
        assert_eq!(
            src.pdf_passwords_for("bank/statement.pdf"),
            vec!["fallback".to_string(), "hunter2".to_string()]
        );
        assert_eq!(
            src.pdf_passwords_for("other/doc.pdf"),
            vec!["fallback".to_string()]
        );
        assert!(src.pdf_passwords_for("notes/a.md").is_empty());

        let dir = tempfile_dir();
        let cfg_path = write_config(
            &dir,
            &format!(
                "  - type: folder\n    path: {}\n    rules: [{{path_glob: \"*\"}}]\n    pdf_passwords:\n      \"\": hunter2\n",
                dir.display()
            ),
        );
        let err = Config::load(&cfg_path).unwrap_err();
        assert!(format!("{err:#}").contains("pdf_passwords"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn unknown_command_capabilities_are_rejected() {
        let dir = tempfile_dir();
        let p = dir.join("collect.yaml");
        std::fs::write(
            &p,
            format!(
                "server:\n  token: test-token-123456\ntools:\n  commands:\n    whsiper: \"whisper {{file}}\"\nsources:\n  - type: folder\n    path: {}\n    rules: [{{path_glob: \"*\"}}]\n",
                dir.display()
            ),
        )
        .unwrap();
        let err = Config::load(&p).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("whsiper") && msg.contains("transcribe"),
            "{msg}"
        );
        cleanup(&dir);
    }

    #[test]
    fn stt_chunk_mb_is_validated() {
        let dir = tempfile_dir();
        for (mb, ok) in [(0u64, false), (20, true), (25, true), (26, false)] {
            let p = dir.join("collect.yaml");
            std::fs::write(
                &p,
                format!(
                    "server:\n  token: test-token-123456\ntools:\n  stt:\n    url: https://example.org/v1/audio/transcriptions\n    chunk_mb: {mb}\nsources:\n  - type: folder\n    path: {}\n    rules: [{{path_glob: \"*\"}}]\n",
                    dir.display()
                ),
            )
            .unwrap();
            assert_eq!(Config::load(&p).is_ok(), ok, "chunk_mb={mb}");
        }
        cleanup(&dir);
    }

    #[test]
    fn ocr_mode_is_validated() {
        let dir = tempfile_dir();
        let p = dir.join("collect.yaml");
        std::fs::write(
            &p,
            format!(
                "server:\n  token: test-token-123456\ntools:\n  ocr_mode: always\nsources:\n  - type: folder\n    path: {}\n",
                dir.display()
            ),
        )
        .unwrap();
        let err = Config::load(&p).unwrap_err();
        assert!(format!("{err:#}").contains("ocr_mode"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn server_connection_resolves_despite_missing_source_folder() {
        let dir = tempfile_dir();
        let missing = dir.join("moved-away");
        let text = format!(
            "server:\n  url: http://127.0.0.1:8799\n  token: test-token-123456\nsources:\n  - type: folder\n    path: {}\n    rules: [{{path_glob: \"*\"}}]\n",
            missing.display()
        );
        // Connection-only resolution (the GUI client proxy) ignores the
        // missing source folder…
        let mut config = Config::parse_unresolved(&text).unwrap();
        let (url, token) = config.resolve_server_connection().unwrap();
        assert_eq!(url, "http://127.0.0.1:8799");
        assert_eq!(token, "test-token-123456");
        assert_eq!(config.server.token.as_deref(), Some("test-token-123456"));
        // …while a full load (the collector) still rejects it.
        let err = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap_err();
        assert!(format!("{err:#}").contains("is not a directory"), "{err:#}");
        cleanup(&dir);
    }

    #[test]
    fn local_path_error_flags_missing_local_paths() {
        let dir = tempfile_dir();
        let existing = dir.join("here");
        std::fs::create_dir_all(&existing).unwrap();
        let missing = dir.join("moved-away");
        let yaml = format!(
            "sources:\n  - type: folder\n    path: {0}\n  - type: folder\n    path: {1}\n  - type: rss\n    path: {0}\n  - type: youtube_takeout\n    path: {0}\n  - type: imap\n    host: imap.example.org\n",
            missing.display(),
            existing.display()
        );
        let config = Config::parse_unresolved(&yaml).unwrap();
        let folder_err = config.sources[0].local_path_error(&dir).unwrap();
        assert!(folder_err.contains("is not a directory"), "{folder_err}");
        assert!(folder_err.contains("moved-away"), "{folder_err}");
        assert_eq!(config.sources[1].local_path_error(&dir), None);
        let rss_err = config.sources[2].local_path_error(&dir).unwrap();
        assert!(rss_err.contains("is not a file"), "{rss_err}");
        let takeout_err = config.sources[3].local_path_error(&dir).unwrap();
        assert!(takeout_err.contains("does not exist"), "{takeout_err}");
        // Remote sources have no local path to check.
        assert_eq!(config.sources[4].local_path_error(&dir), None);
        cleanup(&dir);
    }

    #[test]
    fn sanitize_machine_name_cases() {
        assert_eq!(
            sanitize_machine_name("ThinkPad_X1.local"),
            "thinkpad-x1-local"
        );
        assert_eq!(sanitize_machine_name("  My PC!! "), "my-pc");
        assert_eq!(sanitize_machine_name("--a--b--"), "a--b");
        assert_eq!(sanitize_machine_name(""), "unknown");
        assert_eq!(sanitize_machine_name("!!!"), "unknown");
        assert!(!local_machine_name().is_empty());
    }

    #[test]
    fn saveable_strips_resolved_secrets() {
        // SAFETY: tests run in one process; no other thread reads this var.
        unsafe { std::env::set_var("MEM2_COLLECT_TEST_KEY", "s3cret") }
        let dir = tempfile_dir();
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let text = format!(
            "server:\n  url: http://127.0.0.1:8799\n  token_env: MEM2_COLLECT_TEST_KEY\nsources:\n  - type: folder\n    path: {}\n    rules: [{{filename_glob: \"*.md\"}}]\n",
            dir.join("vault").display()
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        assert_eq!(loaded.config.server.token.as_deref(), Some("s3cret"));

        let yaml = loaded.config.to_yaml().unwrap();
        assert!(!yaml.contains("s3cret"), "resolved token leaked:\n{yaml}");
        assert!(yaml.contains("token_env"), "{yaml}");
        // Round-trip: the saved form parses and edit-validates.
        let mut reparsed = Config::parse_unresolved(&yaml).unwrap();
        reparsed.validate_for_edit(&dir).unwrap();
        cleanup(&dir);
    }

    #[test]
    fn saveable_keeps_var_reference_literal() {
        let mut config = Config::parse_unresolved(
            "server:\n  token: \"${MEM2_COLLECT_TEST_KEY}\"\nsources: []\n",
        )
        .unwrap();
        config.server.token = Some("resolved-value".into());
        // A post-load literal is indistinguishable from a resolved
        // secret, so it is dropped rather than written back.
        assert_eq!(config.saveable().server.token, None);

        let fresh =
            Config::parse_unresolved("server:\n  token: \"${MEM2_COLLECT_TEST_KEY}\"\n").unwrap();
        assert_eq!(
            fresh.saveable().server.token.as_deref(),
            Some("${MEM2_COLLECT_TEST_KEY}")
        );
    }

    #[test]
    fn validate_for_edit_does_not_require_secret_envs() {
        let dir = tempfile_dir();
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let text = format!(
            "server:\n  token_env: MEM2_COLLECT_UNSET_VAR_XYZ\nsources:\n  - type: folder\n    path: {}\n    rules: [{{filename_glob: \"*.md\"}}]\n  - type: youtube_api\n    channel_id: UCx\n    api_key_env: MEM2_COLLECT_UNSET_VAR_XYZ\n  - type: imap\n    host: imap.example.org\n    username: u\n    password_env: MEM2_COLLECT_UNSET_VAR_XYZ\n",
            dir.join("vault").display()
        );
        let mut config = Config::parse_unresolved(&text).unwrap();
        config.validate_for_edit(&dir).unwrap();
        // Resolution (load) still requires the env vars.
        assert!(Config::load_from_str(&text, &dir.join("collect.yaml")).is_err());
        cleanup(&dir);
    }

    #[test]
    fn expand_home_prefers_home_then_userprofile() {
        let old_home = std::env::var_os("HOME");
        let old_profile = std::env::var_os("USERPROFILE");
        // SAFETY: tests run in one process; restored below before asserts
        // that could panic are avoided by checking first.
        unsafe {
            std::env::remove_var("HOME");
            std::env::set_var("USERPROFILE", r"C:\Users\test");
            let expanded = expand_home(Path::new("~/vault"));
            let backslash = expand_home(Path::new("~\\vault"));
            match old_home {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
            match old_profile {
                Some(v) => std::env::set_var("USERPROFILE", v),
                None => std::env::remove_var("USERPROFILE"),
            }
            assert_eq!(expanded, PathBuf::from(r"C:\Users\test").join("vault"));
            assert_eq!(backslash, PathBuf::from(r"C:\Users\test").join(r"vault"));
        }
    }

    fn tempfile_dir() -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "mem2-collect-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    fn cleanup(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }
}
