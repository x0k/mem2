//! `CollectorService`: the library-level lifecycle the CLI binary and a
//! future GUI both drive — run every source once, poll on schedule until
//! told to stop, probe connections for `--check`, and one-shot import a
//! path. Everything that used to live only in `main.rs` (poll loop,
//! `--check` printing, the `--import` synthetic source) is here so a
//! front-end only has to translate events, not re-derive behaviour.
//!
//! The service owns the loaded config and the capture state for its
//! lifetime. Polling stays strictly sequential (one source at a time,
//! state saved after each), exactly as the CLI has always run, so the
//! non-`Sync` state file is never touched concurrently. Stop is
//! cooperative: the shutdown watch is honoured between polls and
//! (when a cancel receiver is installed via `set_cancel`) between
//! items inside a source, but never interrupting a single item
//! mid-flight, which keeps the save-after-each-source guarantee
//! intact.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tracing::field::Field;
use tracing_subscriber::Layer;
use tracing_subscriber::field::Visit;
use tracing_subscriber::layer::Context;
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;

use crate::client::{Client, Stats};
use crate::config::{Config, Loaded, RuleConfig, SourceConfig, SourceKind};
use crate::sources::{Ctx, run_source};
use crate::state::State;
use crate::tools::Tools;

/// Progress notifications from a run, for a front-end log/status view.
#[derive(Debug, Clone)]
pub enum ServiceEvent {
    PollStarted { source: String },
    PollFinished { source: String, stats: Stats },
}

/// One source's outcome from [`CollectorService::run_once`].
#[derive(Debug, Clone, Serialize)]
pub struct SourceOutcome {
    pub source: String,
    pub stats: Stats,
}

/// One probe result from [`CollectorService::run_checks`]: `message` is
/// the human-readable detail (success note or failure chain).
#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    pub label: String,
    pub ok: bool,
    pub message: String,
}

pub struct CollectorService {
    loaded: Loaded,
    dry_run: bool,
    state: State,
    /// Cooperative cancellation: when set and flipped, source loops
    /// stop between items (the item in flight finishes).
    cancel: Option<watch::Receiver<bool>>,
}

impl CollectorService {
    pub fn new(loaded: Loaded, dry_run: bool) -> Result<Self> {
        let mut state = State::load(&loaded.state_path)?;
        // Dry runs record nothing (see State::dry_run): propagate the
        // flag to entries loaded from disk as well as future ones.
        state.dry_run = dry_run;
        for source_state in state.sources.values_mut() {
            source_state.dry_run = dry_run;
        }
        Ok(Self {
            loaded,
            dry_run,
            state,
            cancel: None,
        })
    }

    pub fn from_config_path(path: &Path, dry_run: bool) -> Result<Self> {
        Self::new(Config::load(path)?, dry_run)
    }

    /// Install the cooperative-cancel receiver honoured between items
    /// by source loops (folder files, feed items, IMAP messages,
    /// YouTube entries). The item in flight when it flips finishes;
    /// the run then stops with state saved for completed items.
    pub fn set_cancel(&mut self, cancel: watch::Receiver<bool>) {
        self.cancel = Some(cancel);
    }

    pub fn loaded(&self) -> &Loaded {
        &self.loaded
    }

    fn build_parts(&self) -> Result<(Client, Tools, reqwest::Client)> {
        let client = if self.dry_run {
            Client::DryRun
        } else {
            Client::new(&self.loaded.server_url, &self.loaded.token)?
        };
        let tools = Tools::resolve(&self.loaded.config.tools);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .user_agent("mem2-collect")
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .context("build feed HTTP client")?;
        Ok((client, tools, http))
    }

    /// Run every configured source once, saving state after each.
    /// Equivalent to the CLI's `--once`.
    pub async fn run_once<F: FnMut(ServiceEvent) + Send>(
        &mut self,
        events: &mut F,
    ) -> Result<Vec<SourceOutcome>> {
        let (client, tools, http) = self.build_parts()?;
        let mut outcomes = Vec::new();
        for i in 0..self.loaded.config.sources.len() {
            let name = self.loaded.config.sources[i].name(i);
            events(ServiceEvent::PollStarted {
                source: name.clone(),
            });
            let stats = {
                let ctx = Ctx {
                    client: &client,
                    tools: &tools,
                    http: &http,
                    config: &self.loaded.config,
                    state_path: &self.loaded.state_path,
                    cancel: self.cancel.as_ref(),
                };
                let src = &self.loaded.config.sources[i];
                run_source(src, i, &ctx, &mut self.state).await
            };
            self.state
                .save(&self.loaded.state_path)
                .context("save collector state")?;
            events(ServiceEvent::PollFinished {
                source: name.clone(),
                stats,
            });
            outcomes.push(SourceOutcome {
                source: name,
                stats,
            });
        }
        Ok(outcomes)
    }

    /// One-shot import of a file or folder: a synthetic folder source
    /// with a catch-all rule replaces the configured sources for this
    /// run only (the service's own config is restored afterwards).
    /// Equivalent to the CLI's `--import <path>`.
    pub async fn import_once<F: FnMut(ServiceEvent) + Send>(
        &mut self,
        path: &Path,
        events: &mut F,
    ) -> Result<SourceOutcome> {
        self.run_synthetic(path, SourceKind::Folder, "import", false, None, events)
            .await
    }

    /// One-shot capture of a dropped/picked path (the desktop client's
    /// Capture page): a YouTube Takeout file or a folder containing one
    /// runs through Takeout parsing — fetching published subtitles when
    /// `fetch_subtitles` is set and a `fetch_subtitles` tool is
    /// configured (the synthetic source enables `fetch_transcripts`;
    /// the tool check in `maybe_youtube_transcript` keeps unconfigured
    /// setups on the metadata-only path, and a failed fetch fails the
    /// entry under the default `on_transcript_error: fail` policy);
    /// anything else is a catch-all folder import.
    /// Equivalent to [`Self::import_once`] for non-Takeout paths.
    pub async fn capture_once<F: FnMut(ServiceEvent) + Send>(
        &mut self,
        path: &Path,
        fetch_subtitles: bool,
        fallback_metadata: bool,
        events: &mut F,
    ) -> Result<SourceOutcome> {
        if !path.is_dir() && !path.is_file() {
            anyhow::bail!("capture path {} does not exist", path.display());
        }
        let policy = fallback_metadata.then_some(crate::config::TranscriptErrorPolicy::Fallback);
        if is_takeout_path(path) {
            self.run_synthetic(
                path,
                SourceKind::YoutubeTakeout,
                "capture",
                fetch_subtitles,
                policy,
                events,
            )
            .await
        } else {
            self.run_synthetic(
                path,
                SourceKind::Folder,
                "capture",
                fetch_subtitles,
                policy,
                events,
            )
            .await
        }
    }

    async fn run_synthetic<F: FnMut(ServiceEvent) + Send>(
        &mut self,
        path: &Path,
        kind: SourceKind,
        name: &str,
        fetch_subtitles: bool,
        on_transcript_error: Option<crate::config::TranscriptErrorPolicy>,
        events: &mut F,
    ) -> Result<SourceOutcome> {
        if !path.is_dir() && !path.is_file() {
            anyhow::bail!("import path {} does not exist", path.display());
        }
        let synthetic = SourceConfig {
            name: Some(name.into()),
            kind,
            path: Some(path.to_path_buf()),
            url: None,
            host: None,
            port: None,
            tls: None,
            username: None,
            password: None,
            password_env: None,
            mailbox: None,
            recursive: Some(true),
            interval_secs: None,
            max_per_poll: None,
            fetch_article: None,
            transcribe: None,
            // Takeout captures fetch published subtitles when the
            // caller asked for them (`capture_once`'s toggle) and a
            // `fetch_subtitles` tool is configured (see `capture_once`);
            // `maybe_youtube_transcript` still gates on the tool being
            // present, so this is a no-op without one. The flag also
            // feeds the state fingerprint in `run_youtube_takeout`, so
            // histories first captured metadata-only are re-captured
            // (updated in place) once captions are available.
            fetch_transcripts: (kind == SourceKind::YoutubeTakeout && fetch_subtitles)
                .then_some(true),
            on_transcript_error,
            channel_id: None,
            api_key_env: None,
            api_key: None,
            // Folder: the explicit path argument is itself the scope
            // declaration, so one catch-all rule matches everything.
            // Takeout sources ignore rules (the file itself is the scope).
            rules: if kind == SourceKind::Folder {
                vec![RuleConfig::default()]
            } else {
                Vec::new()
            },
            pre_extract: None,
            post_capture: None,
            id_prefix: None,
            pdf_passwords: std::collections::BTreeMap::new(),
        };
        let saved = std::mem::replace(&mut self.loaded.config.sources, vec![synthetic]);
        let result = self.run_once(events).await;
        self.loaded.config.sources = saved;
        let mut outcomes = result?;
        outcomes.pop().context("import produced no outcome")
    }

    /// Poll on schedule until `shutdown` flips true. Honoured between
    /// sources; state is saved after every poll and once more at exit.
    pub async fn run_daemon<F: FnMut(ServiceEvent) + Send>(
        &mut self,
        shutdown: &mut watch::Receiver<bool>,
        events: &mut F,
    ) -> Result<()> {
        // The daemon's shutdown watch doubles as the between-items
        // cancel signal for source loops.
        self.cancel = Some(shutdown.clone());
        let (client, tools, http) = self.build_parts()?;
        let mut next_due: Vec<std::time::Instant> = self
            .loaded
            .config
            .sources
            .iter()
            .map(|_| std::time::Instant::now())
            .collect();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        'outer: loop {
            tokio::select! {
                _ = tick.tick() => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
            let now = std::time::Instant::now();
            for (i, src) in self.loaded.config.sources.iter().enumerate() {
                if *shutdown.borrow() {
                    break 'outer;
                }
                if now < next_due[i] {
                    continue;
                }
                let name = src.name(i);
                events(ServiceEvent::PollStarted {
                    source: name.clone(),
                });
                let stats = {
                    let ctx = Ctx {
                        client: &client,
                        tools: &tools,
                        http: &http,
                        config: &self.loaded.config,
                        state_path: &self.loaded.state_path,
                        cancel: self.cancel.as_ref(),
                    };
                    run_source(src, i, &ctx, &mut self.state).await
                };
                if let Err(e) = self.state.save(&self.loaded.state_path) {
                    tracing::error!(error = %e, "save collector state failed");
                }
                events(ServiceEvent::PollFinished {
                    source: name,
                    stats,
                });
                let interval = src.interval(self.loaded.config.interval_secs);
                next_due[i] = std::time::Instant::now() + interval;
            }
        }
        self.state
            .save(&self.loaded.state_path)
            .context("save collector state")?;
        Ok(())
    }

    /// Probe every configured connection (the CLI's `--check`): config
    /// summary, mem2 server auth, STT endpoint reachability, and
    /// per-source feed/IMAP/YouTube reachability. Folder/maildir
    /// existence is already covered by config validation at load.
    pub async fn run_checks(loaded: &Loaded) -> Vec<CheckResult> {
        let config = &loaded.config;
        let mut results: Vec<CheckResult> = Vec::new();
        macro_rules! report {
            ($label:expr, $result:expr,) => {
                match $result {
                    Ok(message) => results.push(CheckResult {
                        label: $label,
                        ok: true,
                        message,
                    }),
                    Err(e) => results.push(CheckResult {
                        label: $label,
                        ok: false,
                        message: format!("{e:#}"),
                    }),
                }
            };
        }

        let names: Vec<String> = config
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| s.name(i))
            .collect();
        results.push(CheckResult {
            label: "config".into(),
            ok: true,
            message: format!("{} source(s) [{}]", config.sources.len(), names.join(", ")),
        });

        report!(
            format!("mem2 server {}", loaded.server_url),
            crate::client::check_server(&loaded.server_url, &loaded.token).await,
        );

        let http = match reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("mem2-collect")
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                results.push(CheckResult {
                    label: "build HTTP client".into(),
                    ok: false,
                    message: format!("{e:#}"),
                });
                return results;
            }
        };

        if let Some(url) = &config.tools.stt.url {
            let result = async {
                let resp = http.get(url).send().await.context("GET stt endpoint")?;
                Ok(format!("reachable (HTTP {})", resp.status()))
            };
            report!(
                "stt api".to_string(),
                tokio::time::timeout(Duration::from_secs(15), result)
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
            );
        }

        for (i, src) in config.sources.iter().enumerate() {
            let name = src.name(i);
            match src.kind {
                SourceKind::Rss => {
                    let Some(url) = &src.url else { continue };
                    let result = async {
                        let resp = http.get(url).send().await.context("GET feed")?;
                        if resp.status().is_success() {
                            Ok(format!("HTTP {}", resp.status()))
                        } else {
                            anyhow::bail!("HTTP {}", resp.status())
                        }
                    };
                    report!(
                        format!("feed {name:?} {url}"),
                        tokio::time::timeout(Duration::from_secs(15), result)
                            .await
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
                    );
                }
                SourceKind::Imap => {
                    let result = async {
                        let host = src.host.clone().unwrap_or_default();
                        let port = src.port.unwrap_or(993);
                        let mut client =
                            crate::imap::ImapClient::connect(&host, port, src.tls.unwrap_or(true))
                                .await
                                .context("IMAP connect")?;
                        client
                            .login(
                                src.username.as_deref().unwrap_or(""),
                                src.password.as_deref().unwrap_or(""),
                            )
                            .await
                            .context("IMAP login")?;
                        let mailbox = src.mailbox.clone().unwrap_or_else(|| "INBOX".to_string());
                        client.select(&mailbox).await.context("IMAP select")?;
                        client.logout().await;
                        Ok(format!("login + select {mailbox} OK"))
                    };
                    report!(
                        format!("imap {name:?}"),
                        tokio::time::timeout(Duration::from_secs(20), result)
                            .await
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 20s"))),
                    );
                }
                SourceKind::YoutubeApi => {
                    let (Some(channel), Some(key)) = (&src.channel_id, &src.api_key) else {
                        continue;
                    };
                    let result = async {
                        let resp = http
                            .get("https://www.googleapis.com/youtube/v3/channels")
                            .query(&[
                                ("part", "snippet"),
                                ("id", channel.as_str()),
                                ("key", key.as_str()),
                            ])
                            .send()
                            .await
                            .context("GET YouTube Data API")?;
                        let status = resp.status();
                        let text = resp.text().await.unwrap_or_default();
                        if status.is_success() {
                            Ok(format!("HTTP {status}"))
                        } else {
                            let detail = serde_json::from_str::<serde_json::Value>(&text)
                                .ok()
                                .and_then(|v| {
                                    v.get("error")
                                        .and_then(|e| e.get("message"))
                                        .and_then(|m| m.as_str())
                                        .map(str::to_string)
                                })
                                .unwrap_or_else(|| text.chars().take(200).collect());
                            anyhow::bail!("HTTP {status}: {detail}")
                        }
                    };
                    report!(
                        format!("youtube api {name:?}"),
                        tokio::time::timeout(Duration::from_secs(15), result)
                            .await
                            .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out after 15s"))),
                    );
                }
                _ => {}
            }
        }

        results
    }
}

/// A `tracing` layer forwarding formatted events into a channel, for a
/// front-end log view. Install once at process start instead of the
/// stdout fmt layer (see [`install_log_layer`]).
struct ChannelLayer {
    tx: mpsc::UnboundedSender<String>,
}

struct MessageVisitor {
    message: String,
    fields: String,
}

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            // The `message` field is recorded via Display by the macros;
            // Debug of the recorded value carries the rendered text.
            let rendered = format!("{value:?}");
            self.message = rendered.trim_matches('"').to_string();
        } else {
            self.fields
                .push_str(&format!(" {}={value:?}", field.name()));
        }
    }
}

impl<S> Layer<S> for ChannelLayer
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = MessageVisitor {
            message: String::new(),
            fields: String::new(),
        };
        event.record(&mut visitor);
        let meta = event.metadata();
        let line = if visitor.message.is_empty() {
            format!("[{}] {}:{}", meta.level(), meta.target(), visitor.fields)
        } else if visitor.fields.is_empty() {
            format!("[{}] {}: {}", meta.level(), meta.target(), visitor.message)
        } else {
            format!(
                "[{}] {}: {}{}",
                meta.level(),
                meta.target(),
                visitor.message,
                visitor.fields
            )
        };
        let _ = self.tx.send(line);
    }
}

/// Whether `path` looks like a YouTube Takeout export: a
/// `watch-history.*` file itself, or a folder containing one within
/// depth 4 (mirroring how a `youtube_takeout` source discovers it).
fn is_takeout_path(path: &Path) -> bool {
    fn looks_like_takeout(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.contains("watch-history") || lower.contains("watch_history")
    }
    if path.is_file() {
        return path
            .file_name()
            .is_some_and(|name| looks_like_takeout(&name.to_string_lossy()));
    }
    if path.is_dir() {
        return walkdir::WalkDir::new(path)
            .max_depth(4)
            .into_iter()
            .flatten()
            .any(|entry| {
                entry.file_type().is_file()
                    && looks_like_takeout(&entry.file_name().to_string_lossy())
            });
    }
    false
}

/// Install the forwarding subscriber (with the same env-filter defaults
/// as the CLI's stdout logger) and return the receiving end's sender
/// clone target: events arrive on the returned receiver. Returns
/// `None` if a global subscriber was already installed.
pub fn install_log_layer() -> Option<mpsc::UnboundedReceiver<String>> {
    let (tx, rx) = mpsc::unbounded_channel();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("info,mem2_collect=info,reqwest=warn")
    });
    let subscriber = tracing_subscriber::registry()
        .with(ChannelLayer { tx })
        .with(filter);
    tracing::subscriber::set_global_default(subscriber).ok()?;
    Some(rx)
}

/// Path a GUI should use for its canonical config: `$MEM2_COLLECT_CONFIG`
/// if set, else an existing `./mem2-collect.yaml` in the working
/// directory, else `<home>/.config/mem2-collect/mem2-collect.yaml`
/// (Windows: `%APPDATA%\mem2-collect\mem2-collect.yaml` via `home_dir`
/// plus the platform config convention below).
pub fn default_config_path() -> PathBuf {
    if let Some(p) = std::env::var_os("MEM2_COLLECT_CONFIG") {
        return PathBuf::from(p);
    }
    let local = PathBuf::from("mem2-collect.yaml");
    if local.exists() {
        return local;
    }
    let Some(home) = crate::config::home_dir() else {
        return local;
    };
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata)
                .join("mem2-collect")
                .join("mem2-collect.yaml");
        }
    }
    home.join(".config")
        .join("mem2-collect")
        .join("mem2-collect.yaml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dry_run_once_imports_a_markdown_file() {
        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        std::fs::write(dir.join("vault/note.md"), "# Title\n\nbody text\n").unwrap();
        let text = format!(
            "server:\n  token: test-token-123456\nsources:\n  - name: vault\n    type: folder\n    path: {0}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            dir.join("vault").display()
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, true).unwrap();

        let mut events = Vec::new();
        let outcomes = service
            .run_once(&mut |e| events.push(format!("{e:?}")))
            .await
            .unwrap();
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].source, "vault");
        assert_eq!(outcomes[0].stats.created, 1, "{events:?}");
        assert_eq!(events.len(), 2, "{events:?}");

        // Second run: the state file makes the unchanged file a skip.
        let outcomes = service.run_once(&mut |_| {}).await.unwrap();
        assert_eq!(outcomes[0].stats.created, 1, "second dry run: {outcomes:?}");
        assert_eq!(outcomes[0].stats.skipped, 0, "second dry run: {outcomes:?}");
        // Regression: dry runs simulate success — they must not record
        // files as captured, or real runs would skip them forever.
        assert!(
            service.state.sources.values().all(|s| s.files.is_empty()),
            "dry run recorded state: {:?}",
            service.state.sources.keys().collect::<Vec<_>>()
        );

        // One-shot import of a single file outside the configured source.
        let other = dir.join("other.md");
        std::fs::write(&other, "# Other\n\nmore body\n").unwrap();
        let outcome = service.import_once(&other, &mut |_| {}).await.unwrap();
        assert_eq!(outcome.source, "import");
        assert_eq!(outcome.stats.created, 1);
        // Configured sources are restored after the import.
        assert_eq!(service.loaded().config.sources.len(), 1);
        assert_eq!(
            service.loaded().config.sources[0].name,
            Some("vault".into())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn capture_once_dispatches_takeout_file() {
        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let text = format!(
            "server:\n  token: test-token-123456\nsources:\n  - name: vault\n    type: folder\n    path: {0}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            dir.join("vault").display()
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, true).unwrap();

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.source, "capture");
        assert_eq!(outcome.stats.created, 1, "{outcome:?}");
        // Configured sources are restored afterwards.
        assert_eq!(service.loaded().config.sources.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The fake subtitle tool is a POSIX shell script; Windows CI skips
    // this (the tool-running logic itself is covered there by the
    // `cat`-based tests in `tools.rs`).
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_takeout_fetches_captions_when_tool_configured() {
        use std::os::unix::fs::PermissionsExt as _;
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-captions-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        // Fake yt-dlp: writes one English VTT cue into {dir}.
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf 'WEBVTT\\n\\n00:00.000 --> 00:01.000\\nhello captions\\n' > \"$2/$3.en.vtt\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        // One-shot mock mem2 server: captures the single POST body.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            reader.read_line(&mut first).await.unwrap();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 || line == "\r\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).await.unwrap();
            let payload = r#"{"status":"created"}"#;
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
            String::from_utf8_lossy(&body).into_owned()
        });

        let text = format!(
            "server:\n  url: http://{addr}\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 1, "{outcome:?}");
        let posted = server.await.unwrap();
        assert!(
            posted.contains("hello captions"),
            "captions missing: {posted}"
        );
        assert!(
            posted.contains("Transcript"),
            "transcript marker missing: {posted}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // A transiently failed subtitle fetch must fail the entry (no
    // metadata-only capture, no seen-record) and back off: an
    // immediate re-capture defers instead of re-running yt-dlp, and
    // only once the backoff window passes does it attempt again.
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_transient_subtitle_failure_backs_off_then_retries() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-subfail-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let text = format!(
            "server:\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 1, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 0, "{outcome:?}");
        // Backoff: an immediate re-capture defers the entry instead of
        // re-running yt-dlp.
        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 0, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 1, "{outcome:?}");
        // Rewind the stored retry instant: the next capture attempts
        // (and fails) again.
        let key = "yt-retry:youtube:abc123_-X";
        let src_state = service.state.sources.get_mut("capture").unwrap();
        let raw = src_state.kv.get(key).unwrap().clone();
        let mut parts = raw.splitn(3, ' ');
        let attempts = parts.next().unwrap();
        let _next = parts.next().unwrap();
        let hash = parts.next().unwrap();
        src_state
            .kv
            .insert(key.to_string(), format!("{attempts} 0 {hash}"));
        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.failed, 1, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 0, "{outcome:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // A subtitle fetch that definitively finds no track (yt-dlp exits
    // 0 with no subtitle files) is permanent for these fetch
    // settings: recorded as seen, so later captures skip it without
    // re-running yt-dlp.
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_no_subtitle_track_is_recorded_permanent() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-nosubs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let calls = dir.join("calls");
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho x >> \"{}\"\nexit 0\n", calls.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let text = format!(
            "server:\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 1, "{outcome:?}");

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 0, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 1, "{outcome:?}");
        // yt-dlp ran exactly once across both captures.
        let invocations = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(invocations.lines().count(), 1, "{invocations:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The same sealing applies when yt-dlp reports the video itself
    // is gone (unavailable): permanent, no retry under these settings.
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_unavailable_video_is_recorded_permanent() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-unavailable-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let calls = dir.join("calls");
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho x >> \"{}\"\necho 'ERROR: [youtube] abc123_-X: Video unavailable' >&2\nexit 1\n",
                calls.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let text = format!(
            "server:\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 1, "{outcome:?}");

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 0, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 1, "{outcome:?}");
        let invocations = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(invocations.lines().count(), 1, "{invocations:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // A long capture checkpoints state mid-run: aborting the run
    // (a kill/upgrade) before it finishes still leaves the recorded
    // entries on disk, so the next run resumes by skipping them.
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_checkpoints_state_mid_run() {
        use std::os::unix::fs::PermissionsExt as _;
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-checkpoint-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        let mut entries = String::from("[");
        for i in 0..60 {
            if i > 0 {
                entries.push(',');
            }
            entries.push_str(&format!(
                r#"{{"header":"YouTube","title":"Video {i}","titleUrl":"https://www.youtube.com/watch?v=vid{i:03}","time":"2024-05-01T12:00:00.000Z","subtitles":[{{"name":"Ch","url":"https://www.youtube.com/channel/UCx"}}]}}"#
            ));
        }
        entries.push(']');
        std::fs::write(&takeout, entries).unwrap();
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nsleep 0.05\nprintf 'WEBVTT\\n\\n00:00.000 --> 00:01.000\\nhello\\n' > \"$2/$3.en.vtt\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        // Accepting mock mem2 server: reply created to every POST.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let mut reader = BufReader::new(stream);
                let mut first = String::new();
                let _ = reader.read_line(&mut first).await;
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    let Ok(n) = reader.read_line(&mut line).await else {
                        break;
                    };
                    if n == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body).await;
                let payload = r#"{"status":"created"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = reader.get_mut().write_all(response.as_bytes()).await;
                let _ = reader.get_mut().flush().await;
            }
        });

        let text = format!(
            "server:\n  url: http://{addr}\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let state_path = loaded.state_path.clone();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let run = tokio::spawn(async move {
            service
                .capture_once(&takeout, true, false, &mut |_| {})
                .await
        });
        // Wait until the first mid-run checkpoint lands on disk.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let recorded = loop {
            if let Ok(state) = State::load(&state_path) {
                let n = state
                    .sources
                    .get("capture")
                    .map(|s| s.files.len())
                    .unwrap_or(0);
                if n >= 24 {
                    break n;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "checkpoint never landed"
            );
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        assert!(recorded >= 24);

        run.abort(); // Simulate a kill: future dropped, no end-of-run save.
        let _ = run.await;
        server.abort();

        let state = State::load(&state_path).unwrap();
        let files = &state.sources["capture"].files;
        assert!(files.len() >= 24, "checkpointed {} entries", files.len());
        assert!(
            files.len() < 60,
            "run should have been mid-flight, got {}",
            files.len()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // A pre-flipped cancel flag stops the run before the first item:
    // nothing is captured, nothing is recorded, no failure counted.
    #[tokio::test]
    async fn capture_once_cancelled_before_first_item_captures_nothing() {
        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let text = format!(
            "server:\n  token: test-token-123456\nsources:\n  - name: vault\n    type: folder\n    path: {0}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            dir.join("vault").display()
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, true).unwrap();
        let (_tx, rx) = tokio::sync::watch::channel(true);
        service.set_cancel(rx);

        let outcome = service
            .capture_once(&takeout, true, false, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 0, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 0, "{outcome:?}");
        assert_eq!(outcome.stats.skipped, 0, "{outcome:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // The capture-level fallback choice (GUI toggle) keeps the
    // metadata-only entry when subtitle fetching fails.
    #[cfg(unix)]
    #[tokio::test]
    async fn capture_once_fallback_metadata_keeps_entry_on_failed_subtitles() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-capture-fallback-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("vault")).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let text = format!(
            "server:\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: vault\n    type: folder\n    path: {vault}\n    rules:\n      - filename_glob: \"*.md\"\n        source_type: note\n",
            script = script.display(),
            vault = dir.join("vault").display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, true).unwrap();

        let outcome = service
            .capture_once(&takeout, true, true, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(outcome.stats.created, 1, "{outcome:?}");
        assert_eq!(outcome.stats.failed, 0, "{outcome:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // With `on_transcript_error: fallback`, a failed subtitle fetch
    // keeps the metadata-only entry (and records it as seen).
    #[cfg(unix)]
    #[tokio::test]
    async fn youtube_takeout_fallback_policy_keeps_metadata_entry() {
        use std::os::unix::fs::PermissionsExt as _;
        use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

        let dir = std::env::temp_dir().join(format!(
            "mem2-collect-service-takeout-fallback-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let takeout = dir.join("watch-history.json");
        std::fs::write(
            &takeout,
            br#"[{"header":"YouTube","title":"Watched Lo-fi beats","titleUrl":"https://www.youtube.com/watch?v=abc123_-X","time":"2024-05-01T12:00:00.000Z","subtitles":[{"name":"Chill Channel","url":"https://www.youtube.com/channel/UCx"}]}]"#,
        )
        .unwrap();
        let script = dir.join("fake-yt-dlp.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        // One-shot mock server: accepts the single metadata capture.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            reader.read_line(&mut first).await.unwrap();
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 || line == "\r\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).await.unwrap();
            let payload = r#"{"status":"created"}"#;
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
            String::from_utf8_lossy(&body).into_owned()
        });

        let text = format!(
            "server:\n  url: http://{addr}\n  token: test-token-123456\ntools:\n  commands:\n    fetch_subtitles: \"{script} {{url}} {{dir}} {{stem}}\"\nsources:\n  - name: hist\n    type: youtube_takeout\n    path: {takeout}\n    fetch_transcripts: true\n    on_transcript_error: fallback\n",
            addr = addr,
            script = script.display(),
            takeout = takeout.display(),
        );
        let loaded = Config::load_from_str(&text, &dir.join("collect.yaml")).unwrap();
        let mut service = CollectorService::new(loaded, false).unwrap();

        let outcomes = service.run_once(&mut |_| {}).await.unwrap();
        assert_eq!(outcomes.len(), 1, "{outcomes:?}");
        assert_eq!(outcomes[0].stats.created, 1, "{outcomes:?}");
        assert_eq!(outcomes[0].stats.failed, 0, "{outcomes:?}");
        let posted = server.await.unwrap();
        assert!(
            !posted.contains("Transcript"),
            "fallback entry must be metadata-only: {posted}"
        );
        // Recorded as seen: the next run skips it.
        let outcomes = service.run_once(&mut |_| {}).await.unwrap();
        assert_eq!(outcomes[0].stats.skipped, 1, "{outcomes:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_config_path_prefers_env() {
        // SAFETY: restored below; other tests do not read this var.
        let old = std::env::var_os("MEM2_COLLECT_CONFIG");
        unsafe { std::env::set_var("MEM2_COLLECT_CONFIG", "/tmp/x.yaml") }
        let path = default_config_path();
        match old {
            Some(v) => unsafe { std::env::set_var("MEM2_COLLECT_CONFIG", v) },
            None => unsafe { std::env::remove_var("MEM2_COLLECT_CONFIG") },
        }
        assert_eq!(path, PathBuf::from("/tmp/x.yaml"));
    }
}
