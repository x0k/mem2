//! mem2-collect desktop GUI: a thin Tauri shell around the
//! `mem2-collect` library (`CollectorService`). The Svelte frontend
//! edits a redacted view of the YAML config; resolved secret values
//! never round-trip to JavaScript (password fields are masked and a
//! blank means "keep what's in the file"), and the raw-YAML view reads
//! and writes the config file verbatim so hand-edited comments survive.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use mem2_collect::config::Config;
use mem2_collect::service::{CollectorService, ServiceEvent};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tauri::Manager;
use tauri::async_runtime::JoinHandle;
use tauri::ipc::Channel;
use tokio::sync::{Mutex, broadcast, watch};

/// Structured command error serialized to the frontend. `kind` lets
/// callers distinguish busy/validation/io/http failures without parsing
/// prose; `path` carries the offending file for io errors.
#[derive(Debug, Clone, Serialize)]
pub struct GuiError {
    kind: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

impl GuiError {
    fn msg(message: impl Into<String>) -> Self {
        Self {
            kind: "error",
            message: message.into(),
            path: None,
        }
    }

    fn busy(message: impl Into<String>) -> Self {
        Self {
            kind: "busy",
            message: message.into(),
            path: None,
        }
    }

    fn validation(message: impl Into<String>) -> Self {
        Self {
            kind: "validation",
            message: message.into(),
            path: None,
        }
    }

    fn http(message: impl Into<String>) -> Self {
        Self {
            kind: "http",
            message: message.into(),
            path: None,
        }
    }

    fn io(path: &Path, e: &std::io::Error) -> Self {
        Self {
            kind: "io",
            message: format!("{e}"),
            path: Some(path.display().to_string()),
        }
    }
}

impl std::fmt::Display for GuiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl From<String> for GuiError {
    fn from(message: String) -> Self {
        Self::msg(message)
    }
}

impl From<&str> for GuiError {
    fn from(message: &str) -> Self {
        Self::msg(message.to_string())
    }
}

impl From<anyhow::Error> for GuiError {
    fn from(e: anyhow::Error) -> Self {
        Self::msg(format!("{e:#}"))
    }
}

type CmdResult<T> = Result<T, GuiError>;

struct AppInner {
    config_path: PathBuf,
    /// JSON stream messages (`log` / `poll-started` / `poll-finished`)
    /// fanned out to subscribed log views.
    log_tx: broadcast::Sender<String>,
    /// Bounded replay of recent broadcast lines, delivered to a log
    /// view when it subscribes so lines emitted before subscription
    /// (or while it was gone) are not silently lost.
    log_replay: Mutex<std::collections::VecDeque<String>>,
    /// Serializes one-shot runs against the daemon's lifetime.
    run_lock: Arc<Mutex<()>>,
    /// Shared HTTP client for client-proxy calls (connection/TLS reuse);
    /// config (URL/token) is still re-loaded per call so runtime key
    /// changes take effect immediately.
    http_client: reqwest::Client,
    daemon: Mutex<DaemonShared>,
    /// The tray menu's Start/Stop toggle item, once the tray is built;
    /// its label is kept in sync with the actual daemon state.
    tray_toggle: std::sync::Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
}

#[derive(Clone)]
struct AppState {
    inner: Arc<AppInner>,
}

impl std::ops::Deref for AppState {
    type Target = AppInner;

    fn deref(&self) -> &AppInner {
        &self.inner
    }
}

#[derive(Default)]
struct DaemonShared {
    shutdown: Option<watch::Sender<bool>>,
    handle: Option<JoinHandle<anyhow::Result<()>>>,
}

fn broadcast(state: &AppInner, value: &Value) {
    let message = value.to_string();
    if let Ok(mut replay) = state.log_replay.try_lock() {
        if replay.len() >= 512 {
            replay.pop_front();
        }
        replay.push_back(message.clone());
    }
    let _ = state.log_tx.send(message);
}

fn event_sink(tx: broadcast::Sender<String>) -> impl FnMut(ServiceEvent) {
    move |event| {
        let value = match event {
            ServiceEvent::PollStarted { source } => {
                json!({"kind": "poll-started", "source": source})
            }
            ServiceEvent::PollFinished { source, stats } => {
                json!({"kind": "poll-finished", "source": source, "stats": stats})
            }
        };
        let _ = tx.send(value.to_string());
    }
}

async fn daemon_is_running(inner: &AppInner) -> bool {
    let daemon = inner.daemon.lock().await;
    daemon
        .handle
        .as_ref()
        .is_some_and(|handle| !handle.inner().is_finished())
}

async fn start_daemon_inner(inner: &AppInner, dry_run: bool) -> CmdResult<()> {
    require_config_file(inner)?;
    // The guard moves into the daemon task below, so the lock is held
    // exactly for the daemon's lifetime and released when it ends.
    // Keeping it in shared state leaks it past a stopped daemon: every
    // later start fails busy and run_once blocks forever.
    let guard = inner.run_lock.clone().try_lock_owned().map_err(|_| {
        GuiError::busy("collector is busy (daemon already running or a run in progress)")
    })?;
    // Build the service (sync config load incl. keyring lookup) off the
    // async runtime and before taking the daemon lock.
    let config_path = inner.config_path.clone();
    let service = tauri::async_runtime::spawn_blocking(move || {
        CollectorService::from_config_path(&config_path, dry_run)
            .map_err(|e| GuiError::msg(format!("{e:#}")))
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    let mut daemon = inner.daemon.lock().await;
    if daemon
        .handle
        .as_ref()
        .is_some_and(|handle| !handle.inner().is_finished())
    {
        return Err("collector daemon is already running".into());
    }
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let mut sink = event_sink(inner.log_tx.clone());
    let log_tx = inner.log_tx.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let _guard = guard;
        let mut service = service;
        let result = service.run_daemon(&mut shutdown_rx, &mut sink).await;
        match &result {
            Ok(()) => tracing::info!("collector daemon stopped"),
            Err(e) => {
                tracing::error!(error = %e, "collector daemon stopped with an error");
                let _ = log_tx.send(
                    json!({"kind": "log", "line": format!("[daemon] stopped with an error: {e:#}")})
                        .to_string(),
                );
            }
        }
        result
    });
    daemon.shutdown = Some(shutdown_tx);
    daemon.handle = Some(handle);
    Ok(())
}

async fn stop_daemon_inner(inner: &AppInner) -> CmdResult<()> {
    let (shutdown, handle) = {
        let mut daemon = inner.daemon.lock().await;
        (daemon.shutdown.take(), daemon.handle.take())
    };
    if let Some(tx) = shutdown {
        let _ = tx.send(true);
    }
    if let Some(handle) = handle {
        // Wait for the daemon to actually finish (its run-lock guard
        // drops with the task) so a following start/run cannot race
        // its state file.
        match handle.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::error!(error = %e, "collector daemon stopped with an error"),
            Err(e) => tracing::error!(error = %e, "collector daemon task failed to join"),
        }
    }
    Ok(())
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(e) = window.show() {
            tracing::warn!(error = %e, "failed to show main window");
        }
        if let Err(e) = window.set_focus() {
            tracing::warn!(error = %e, "failed to focus main window");
        }
    }
}

// ---------------------------------------------------------------------------
// Config file handling

/// Load the on-disk config, or an empty default when no config file
/// exists yet. A missing file is deliberately NOT created here: on
/// first launch the GUI must be able to tell "never set up" (see
/// `app_info`'s `config_exists`) and show its connection-setup dialog;
/// the file appears only when the user saves settings (`save_config` /
/// `save_config_text` create it).
fn load_or_default_config(path: &Path) -> anyhow::Result<Config> {
    if !path.exists() {
        return Ok(Config::default());
    }
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    Config::parse_unresolved(&text)
}

/// Every command that actually talks to sources/the server requires a
/// saved config first (the GUI blocks its UI behind connection setup
/// until then; this keeps the tray menu from bypassing the dialog).
fn require_config_file(inner: &AppInner) -> CmdResult<()> {
    if inner.config_path.exists() {
        Ok(())
    } else {
        Err("no collector config yet: finish connection setup first".into())
    }
}

/// Serialize the unresolved config for the form view, redacting literal
/// secrets: a literal server token / IMAP password becomes null plus a
/// `__…LiteralSet` flag (so save can restore it from the file), and
/// `pdf_passwords` values become "" (blank = keep on save).
fn redacted_config_value(config: &Config) -> CmdResult<Value> {
    let mut value = serde_json::to_value(config)
        .map_err(|e| GuiError::msg(format!("serialize config for form: {e}")))?;
    if let Some(server) = value.get_mut("server").and_then(Value::as_object_mut) {
        redact_literal(server, "token", "__tokenLiteralSet");
        server.insert(
            "__keyringTokenSet".to_string(),
            Value::Bool(mem2_collect::config::keyring_has_token()),
        );
    }
    if let Some(sources) = value.get_mut("sources").and_then(Value::as_array_mut) {
        for source in sources.iter_mut().filter_map(Value::as_object_mut) {
            redact_literal(source, "password", "__passwordLiteralSet");
            if let Some(passwords) = source
                .get_mut("pdf_passwords")
                .and_then(Value::as_object_mut)
            {
                for entry in passwords.values_mut() {
                    *entry = Value::String(String::new());
                }
            }
        }
    }
    Ok(value)
}

fn redact_literal(obj: &mut Map<String, Value>, key: &str, flag: &str) {
    // Only a whole-string `${VAR}` is an env reference (kept, it carries
    // no secret); anything else containing `${` is a literal secret and
    // must be redacted like any other.
    let is_env_ref = |v: &str| {
        let v = v.trim();
        v.starts_with("${")
            && v.ends_with('}')
            && !v[2..v.len().saturating_sub(1)].contains(['{', '}'])
    };
    let is_literal = obj
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|v| !is_env_ref(v));
    if is_literal {
        obj.insert(key.to_string(), Value::Null);
        obj.insert(flag.to_string(), Value::Bool(true));
    }
}

fn strip_dunder_flags(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| !k.starts_with("__"));
            for child in map.values_mut() {
                strip_dunder_flags(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                strip_dunder_flags(item);
            }
        }
        _ => {}
    }
}

/// Reattach secrets that the form view redacted: per-source passwords
/// flagged `__passwordLiteralSet` (captured by index by the caller —
/// the server token flag is handled there too) and blanked
/// `pdf_passwords` entries are restored from the existing (unresolved)
/// file config, matched by name, then by index.
fn restore_redacted_secrets(incoming: &mut Config, existing: &Config, password_flags: &[bool]) {
    for (i, src) in incoming.sources.iter_mut().enumerate() {
        let prior = existing
            .sources
            .iter()
            .find(|p| p.name == src.name && src.name.is_some())
            .or_else(|| existing.sources.get(i));
        let Some(prior) = prior else { continue };
        let flagged = password_flags.get(i).copied().unwrap_or(false);
        if src.password.is_none()
            && (flagged || (src.password_env.is_some() && prior.password_env.is_none()))
        {
            src.password.clone_from(&prior.password);
        }
        for (glob, value) in src.pdf_passwords.iter_mut() {
            if value.is_empty()
                && let Some(old) = prior.pdf_passwords.get(glob)
            {
                *value = old.clone();
            }
        }
    }
}

/// Parse a form-submitted config value into a `Config` with redacted
/// secrets restored from the file on disk. Single implementation behind
/// both `save_config` (persist) and `loaded_from_draft` (test without
/// saving) so the two paths cannot drift.
///
/// The `__…LiteralSet` flags are captured before stripping. If a config
/// file exists but cannot be read or parsed, the error propagates:
/// proceeding would silently overwrite the disk secrets with the
/// redacted (null/blank) form values. Only a missing file (first run)
/// skips restoration.
fn config_from_form_value(value: Value, config_path: &Path) -> CmdResult<Config> {
    let mut value = value;
    let had_token_flag = value
        .get("server")
        .and_then(|s| s.get("__tokenLiteralSet"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let password_flags: Vec<bool> = value
        .get("sources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|s| {
                    s.get("__passwordLiteralSet")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    strip_dunder_flags(&mut value);
    let mut incoming: Config = serde_json::from_value(value)
        .map_err(|e| GuiError::validation(format!("invalid config from form: {e}")))?;
    if config_path.exists() {
        let text =
            std::fs::read_to_string(config_path).map_err(|e| GuiError::io(config_path, &e))?;
        let existing =
            Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        if had_token_flag && incoming.server.token.is_none() {
            incoming.server.token = existing.server.token.clone();
        }
        restore_redacted_secrets(&mut incoming, &existing, &password_flags);
    }
    Ok(incoming)
}

fn config_base_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Write the config file atomically (sibling temp file, fsync, rename)
/// with owner-only permissions on Unix — the file can hold literal
/// secrets, and a crash mid-write must not truncate it.
fn persist_config_text(config_path: &Path, text: &str) -> CmdResult<()> {
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| GuiError::io(parent, &e))?;
    }
    let tmp_path = config_path.with_extension("yaml.tmp");
    let write_result = (|| {
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp_path, text)?;
        }
        std::fs::rename(&tmp_path, config_path)?;
        Ok::<(), std::io::Error>(())
    })();
    write_result.map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        GuiError::io(config_path, &e)
    })
}

// ---------------------------------------------------------------------------
// Commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    config_path: String,
    config_exists: bool,
    platform: String,
    daemon_running: bool,
}

#[tauri::command]
async fn app_info(state: tauri::State<'_, AppState>) -> CmdResult<AppInfo> {
    Ok(AppInfo {
        config_path: state.config_path.display().to_string(),
        config_exists: state.config_path.exists(),
        platform: std::env::consts::OS.to_string(),
        daemon_running: daemon_is_running(state.inner.as_ref()).await,
    })
}

#[derive(Serialize)]
struct ConfigView {
    config: Value,
}

#[tauri::command]
async fn get_config(state: tauri::State<'_, AppState>) -> CmdResult<ConfigView> {
    let path = state.config_path.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        let config = load_or_default_config(&path).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        redacted_config_value(&config)
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    Ok(ConfigView { config: value })
}

#[tauri::command]
async fn save_config(state: tauri::State<'_, AppState>, config: Value) -> CmdResult<ConfigView> {
    let path = state.config_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let mut incoming = config_from_form_value(config, &path)?;
        incoming
            .validate_for_edit(&config_base_dir(&path))
            .map_err(|e| GuiError::msg(format!("{e:#}")))?;
        let yaml = incoming
            .to_yaml()
            .map_err(|e| GuiError::msg(format!("{e:#}")))?;
        persist_config_text(&path, &yaml)
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    get_config(state).await
}

#[tauri::command]
async fn get_config_text(state: tauri::State<'_, AppState>) -> CmdResult<String> {
    if !state.config_path.exists() {
        return Ok(String::new());
    }
    std::fs::read_to_string(&state.config_path).map_err(|e| GuiError::io(&state.config_path, &e))
}

#[tauri::command]
async fn save_config_text(
    state: tauri::State<'_, AppState>,
    text: String,
) -> CmdResult<ConfigView> {
    let path = state.config_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<()> {
        let mut config =
            Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        config
            .validate_for_edit(&config_base_dir(&path))
            .map_err(|e| GuiError::msg(format!("{e:#}")))?;
        persist_config_text(&path, &text)
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    get_config(state).await
}

/// Resolve a form draft into a fully loaded config for checking, without
/// writing it to disk: `config_from_form_value` restores redacted
/// secrets, then the draft is resolved in memory (env refs expanded,
/// validated). This lets test buttons check the values on screen —
/// including before a config file exists at all (first-run wizard) —
/// without persisting edits.
fn loaded_from_draft(value: Value, config_path: &Path) -> CmdResult<mem2_collect::config::Loaded> {
    let incoming = config_from_form_value(value, config_path)?;
    // Resolve in memory — no saveable-YAML round-trip, which would
    // strip the literal secrets just restored above.
    incoming
        .resolve(&config_base_dir(config_path))
        .map_err(|e| GuiError::msg(format!("{e:#}")))
}

#[tauri::command]
async fn run_check(
    state: tauri::State<'_, AppState>,
    config: Option<Value>,
) -> CmdResult<Vec<mem2_collect::service::CheckResult>> {
    if config.is_none() {
        require_config_file(state.inner.as_ref())?;
    }
    let path = state.config_path.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || match config {
        Some(value) => loaded_from_draft(value, &path),
        None => Config::load(&path).map_err(|e| GuiError::msg(format!("{e:#}"))),
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    Ok(CollectorService::run_checks(&loaded).await)
}

/// Store (or, with an empty key, delete) the server API key in the OS
/// keyring. The value never touches the config file; config loads fall
/// back to the keyring entry (see `load_from_str`), so it takes effect
/// on the next check/run without restarting the app or the daemon.
/// Relaunch the app in place after an updater install (the frontend
/// calls this once downloadAndInstall completes).
#[tauri::command]
fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

#[tauri::command]
async fn set_server_api_key(key: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = key.trim();
        if key.is_empty() {
            mem2_collect::config::keyring_delete_token()
        } else {
            mem2_collect::config::keyring_set_token(key)
        }
        .map_err(|e| GuiError::msg(format!("{e:#}")))
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))?
}

#[tauri::command]
async fn run_once(
    state: tauri::State<'_, AppState>,
    dry_run: bool,
) -> CmdResult<Vec<mem2_collect::service::SourceOutcome>> {
    require_config_file(state.inner.as_ref())?;
    let _guard = state.run_lock.clone().try_lock_owned().map_err(|_| {
        GuiError::busy("collector is busy (daemon already running or a run in progress)")
    })?;
    let config_path = state.config_path.clone();
    let mut service = tauri::async_runtime::spawn_blocking(move || {
        CollectorService::from_config_path(&config_path, dry_run)
            .map_err(|e| GuiError::msg(format!("{e:#}")))
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    let mut sink = event_sink(state.log_tx.clone());
    service
        .run_once(&mut sink)
        .await
        .map_err(|e| GuiError::msg(format!("{e:#}")))
}

#[tauri::command]
async fn capture_path(
    state: tauri::State<'_, AppState>,
    path: String,
    dry_run: bool,
) -> CmdResult<mem2_collect::service::SourceOutcome> {
    require_config_file(state.inner.as_ref())?;
    let _guard = state.run_lock.clone().try_lock_owned().map_err(|_| {
        GuiError::busy("collector is busy (daemon already running or a run in progress)")
    })?;
    let config_path = state.config_path.clone();
    let mut service = tauri::async_runtime::spawn_blocking(move || {
        CollectorService::from_config_path(&config_path, dry_run)
            .map_err(|e| GuiError::msg(format!("{e:#}")))
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    let mut sink = event_sink(state.log_tx.clone());
    service
        .capture_once(Path::new(&path), &mut sink)
        .await
        .map_err(|e| GuiError::msg(format!("{e:#}")))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourcePreview {
    name: String,
    items: u64,
    latest_mtime_secs: f64,
    samples: Vec<String>,
}

/// The collector config JSON Schema (same document
/// `mem2-collect --print-schema` emits), for the Raw config reference
/// panel. Static per binary build — no config file involved.
#[tauri::command]
async fn config_schema() -> CmdResult<String> {
    static CACHE: std::sync::OnceLock<CmdResult<String>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            mem2_collect::config::json_schema().map_err(|e| GuiError::msg(format!("{e:#}")))
        })
        .clone()
}

/// Per-source preview data from the collector state file (item counts,
/// latest item mtimes, a few sample external ids), for display on the
/// Sources cards. The state path is resolved from the *unresolved*
/// config, so this works even when secret env vars are unset or a
/// source folder is temporarily missing.
#[tauri::command]
async fn source_previews(state: tauri::State<'_, AppState>) -> CmdResult<Vec<SourcePreview>> {
    require_config_file(state.inner.as_ref())?;
    let path = state.config_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<SourcePreview>> {
        let text = std::fs::read_to_string(&path).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        let cfg = Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        let base_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let state_path = match &cfg.state_file {
            Some(p) => {
                let expanded = mem2_collect::config::expand_home(p);
                if expanded.is_absolute() {
                    expanded
                } else {
                    base_dir.join(expanded)
                }
            }
            None => base_dir.join("mem2-collect.state.json"),
        };
        let loaded = mem2_collect::state::State::load(&state_path)
            .map_err(|e| GuiError::msg(format!("{e:#}")))?;
        Ok(cfg
            .sources
            .iter()
            .enumerate()
            .map(|(i, src)| {
                let name = src.name(i);
                let Some(source_state) = loaded.sources.get(&name) else {
                    return SourcePreview {
                        name,
                        items: 0,
                        latest_mtime_secs: 0.0,
                        samples: Vec::new(),
                    };
                };
                let mut by_mtime: Vec<(&String, i128)> = source_state
                    .files
                    .iter()
                    .map(|(external_id, file)| (external_id, file.mtime_ns))
                    .collect();
                by_mtime.sort_by(|a, b| b.1.cmp(&a.1));
                let latest_mtime_secs = by_mtime
                    .first()
                    .map(|(_, mtime_ns)| *mtime_ns as f64 / 1_000_000_000.0)
                    .unwrap_or(0.0);
                let samples = by_mtime
                    .iter()
                    .take(3)
                    .map(|(external_id, _)| sample_label(external_id.as_str()))
                    .collect();
                SourcePreview {
                    name,
                    items: source_state.files.len() as u64,
                    latest_mtime_secs,
                    samples,
                }
            })
            .collect())
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))?
}

/// Folder external ids are `{prefix}:{source}:{relpath}`; preview rows
/// show the relpath. Other sources keep their raw external id.
fn sample_label(external_id: &str) -> String {
    let mut parts = external_id.splitn(3, ':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(_), Some(rest)) => rest.to_string(),
        _ => external_id.to_string(),
    }
}

#[tauri::command]
async fn subscribe_logs(
    state: tauri::State<'_, AppState>,
    on_message: Channel<String>,
) -> CmdResult<()> {
    let mut rx = state.log_tx.subscribe();
    let replay: Vec<String> = state.log_replay.lock().await.drain(..).collect();
    tauri::async_runtime::spawn(async move {
        for message in replay {
            if on_message.send(message).is_err() {
                return;
            }
        }
        loop {
            match rx.recv().await {
                Ok(message) => {
                    if on_message.send(message).is_err() {
                        break;
                    }
                }
                // Fell behind during a verbose poll: surface the gap
                // instead of silently skipping lines.
                Err(broadcast::error::RecvError::Lagged(dropped)) => {
                    let notice = json!({"kind": "log", "line": format!("... {dropped} messages dropped ...")});
                    if on_message.send(notice.to_string()).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    Ok(())
}

#[tauri::command]
async fn start_daemon(state: tauri::State<'_, AppState>, dry_run: bool) -> CmdResult<()> {
    start_daemon_inner(state.inner.as_ref(), dry_run).await
}

#[tauri::command]
async fn stop_daemon(state: tauri::State<'_, AppState>) -> CmdResult<()> {
    stop_daemon_inner(state.inner.as_ref()).await
}

#[tauri::command]
async fn daemon_status(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    Ok(daemon_is_running(state.inner.as_ref()).await)
}

// ---------------------------------------------------------------------------
// Client API proxy: the client pages (search / documents / capture) call
// the mem2 server through these commands. The bearer token is resolved
// here from the collector config (`Config::load`) and never crosses to
// JavaScript — the frontend sends request shapes and receives response
// JSON passed through as `serde_json::Value`.
// ---------------------------------------------------------------------------

async fn loaded_client(state: &AppState) -> CmdResult<(String, String, reqwest::Client)> {
    require_config_file(state.inner.as_ref())?;
    let path = state.config_path.clone();
    let loaded = tauri::async_runtime::spawn_blocking(move || Config::load(&path))
        .await
        .map_err(|e| GuiError::msg(format!("{e:#}")))?
        .map_err(|e| GuiError::msg(format!("{e:#}")))?;
    if let Ok(url) = reqwest::Url::parse(&loaded.server_url)
        && url.scheme() == "http"
        && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"))
    {
        tracing::warn!(
            url = %loaded.server_url,
            "sending the API key over plaintext HTTP to a non-loopback host"
        );
    }
    Ok((loaded.server_url, loaded.token, state.http_client.clone()))
}

fn client_url(base: &str, segments: &[&str]) -> CmdResult<reqwest::Url> {
    let mut url = reqwest::Url::parse(&format!("{}/", base.trim_end_matches('/')))
        .map_err(|e| GuiError::validation(format!("invalid server URL {base:?}: {e}")))?;
    url.path_segments_mut()
        .map_err(|_| GuiError::validation(format!("server URL cannot be a base: {base:?}")))?
        .extend(segments.iter().copied());
    Ok(url)
}

fn query_pairs(query: &Value) -> CmdResult<Vec<(String, String)>> {
    let mut pairs = Vec::new();
    let Some(obj) = query.as_object() else {
        return Err("query parameters must be a JSON object".into());
    };
    for (key, value) in obj {
        match value {
            Value::Null => {}
            Value::String(s) => pairs.push((key.clone(), s.clone())),
            Value::Number(n) => pairs.push((key.clone(), n.to_string())),
            Value::Bool(b) => pairs.push((key.clone(), b.to_string())),
            Value::Array(items) => {
                for item in items {
                    match item.as_str() {
                        Some(s) => pairs.push((key.clone(), s.to_string())),
                        None => {
                            return Err(GuiError::validation(format!(
                                "query parameter {key:?} must be a string or array of strings"
                            )));
                        }
                    }
                }
            }
            _ => {
                return Err(GuiError::validation(format!(
                    "query parameter {key:?} must be a string, number, boolean, or array of strings"
                )));
            }
        }
    }
    Ok(pairs)
}

async fn client_request(
    state: &AppState,
    method: reqwest::Method,
    segments: &[&str],
    query: Vec<(String, String)>,
    body: Option<Value>,
    idempotency_key: Option<String>,
) -> CmdResult<Value> {
    let (base, token, client) = loaded_client(state).await?;
    let url = client_url(&base, segments)?;
    let mut req = client.request(method, url).query(&query).bearer_auth(token);
    if let Some(body) = body {
        req = req.json(&body);
    }
    if let Some(key) = idempotency_key.filter(|k| !k.trim().is_empty()) {
        req = req.header("idempotency-key", key);
    }
    let mut resp = req
        .send()
        .await
        .map_err(|e| GuiError::msg(format!("{e:#}")))?;
    let status = resp.status();
    // Cap the buffered body: a broken/malicious server must not be able
    // to OOM the GUI process with an unbounded response.
    const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| GuiError::msg(format!("{e:#}")))?
    {
        if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(GuiError::http(format!(
                "server response exceeds {MAX_RESPONSE_BYTES} bytes"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| text.chars().take(300).collect::<String>());
        return Err(GuiError::http(format!("HTTP {status}: {detail}")));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text)
        .map_err(|e| GuiError::http(format!("invalid JSON from server: {e}")))
}

#[tauri::command]
async fn client_search(state: tauri::State<'_, AppState>, body: Value) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::POST,
        &["search"],
        Vec::new(),
        Some(body),
        None,
    )
    .await
}

#[tauri::command]
async fn client_list_documents(
    state: tauri::State<'_, AppState>,
    query: Value,
) -> CmdResult<Value> {
    let pairs = query_pairs(&query)?;
    client_request(
        &state,
        reqwest::Method::GET,
        &["documents"],
        pairs,
        None,
        None,
    )
    .await
}

#[tauri::command]
async fn client_list_categories(state: tauri::State<'_, AppState>) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::GET,
        &["categories"],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
async fn client_get_document(state: tauri::State<'_, AppState>, id: String) -> CmdResult<Value> {
    if id.trim().is_empty() {
        return Err("document id is required".into());
    }
    client_request(
        &state,
        reqwest::Method::GET,
        &["documents", &id],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
async fn client_get_related(
    state: tauri::State<'_, AppState>,
    id: String,
    limit: Option<u32>,
) -> CmdResult<Value> {
    if id.trim().is_empty() {
        return Err("document id is required".into());
    }
    let query = match limit {
        Some(limit) => vec![("limit".to_string(), limit.to_string())],
        None => Vec::new(),
    };
    client_request(
        &state,
        reqwest::Method::GET,
        &["documents", &id, "related"],
        query,
        None,
        None,
    )
    .await
}

#[tauri::command]
async fn client_delete_document(state: tauri::State<'_, AppState>, id: String) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::DELETE,
        &["documents", &id],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
async fn client_create_document(
    state: tauri::State<'_, AppState>,
    body: Value,
    idempotency_key: Option<String>,
) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::POST,
        &["documents"],
        Vec::new(),
        Some(body),
        idempotency_key,
    )
    .await
}

// ---------------------------------------------------------------------------

/// Relabel the tray Start/Stop toggle to match the daemon's state.
fn set_tray_toggle_label(inner: &AppInner, running: bool) {
    let slot = inner.tray_toggle.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(item) = &*slot
        && let Err(e) = item.set_text(if running {
            "Stop polling"
        } else {
            "Start polling"
        })
    {
        tracing::warn!(error = %e, "failed to update tray toggle label");
    }
}

/// Build the tray icon and menu. A free function taking an owned-scope
/// handle (not the `setup` closure's borrowed `app`) so the tray
/// builder's lifetimes stay inside this function.
fn setup_tray(handle: &tauri::AppHandle, tray_state: AppState) -> tauri::Result<()> {
    let open_item = tauri::menu::MenuItemBuilder::with_id("open", "Open mem2").build(handle)?;
    // One toggle item, relabelled to match the daemon's actual state
    // (see set_tray_toggle_label + the watcher in `run`), instead of
    // always showing both Start and Stop.
    let toggle_item =
        tauri::menu::MenuItemBuilder::with_id("toggle", "Start polling").build(handle)?;
    *tray_state
        .tray_toggle
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(toggle_item.clone());
    let quit_item = tauri::menu::MenuItemBuilder::with_id("quit", "Quit").build(handle)?;
    let menu = tauri::menu::Menu::with_items(handle, &[&open_item, &toggle_item, &quit_item])?;

    let mut tray = tauri::tray::TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("mem2")
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "toggle" => {
                let inner = tray_state.inner.clone();
                tauri::async_runtime::spawn(async move {
                    let result = if daemon_is_running(&inner).await {
                        stop_daemon_inner(&inner).await
                    } else {
                        start_daemon_inner(&inner, false).await
                    };
                    if let Err(e) = result {
                        broadcast(
                            &inner,
                            &json!({"kind": "log", "line": format!("[tray] {e}")}),
                        );
                    }
                    set_tray_toggle_label(&inner, daemon_is_running(&inner).await);
                });
            }
            "quit" => {
                let inner = tray_state.inner.clone();
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    // Drain the daemon first so an in-flight poll's final
                    // state save is not lost to process exit.
                    let _ = stop_daemon_inner(&inner).await;
                    app.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::Click {
                button: tauri::tray::MouseButton::Left,
                button_state: tauri::tray::MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = handle.default_window_icon().cloned() {
        tray = tray.icon(icon);
    }
    tray.build(handle)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (log_tx, _) = broadcast::channel::<String>(1024);
    let config_path = mem2_collect::service::default_config_path();
    let state = AppState {
        inner: Arc::new(AppInner {
            config_path,
            log_tx,
            log_replay: Mutex::new(std::collections::VecDeque::new()),
            run_lock: Arc::new(Mutex::new(())),
            http_client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(120))
                .user_agent("mem2-collect-gui")
                .build()
                .expect("build HTTP client"),
            daemon: Mutex::new(DaemonShared::default()),
            tray_toggle: std::sync::Mutex::new(None),
        }),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A second autostart launch (--hidden) must not pop the
            // window of the already-running tray instance.
            if !args.iter().any(|a| a == "--hidden") {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .setup(|app| {
            // The window starts hidden (tauri.conf.json) so autostart
            // launches stay in the tray; show it unless launched with
            // --hidden (autostart) — second-instance launches without
            // the flag still surface it via show_main_window.
            if !std::env::args().any(|a| a == "--hidden") {
                if let Some(window) = app.handle().get_webview_window("main") {
                    let _ = window.show();
                }
            }
            // Route tracing into the log broadcast instead of a console
            // (release builds are GUI-subsystem with no console).
            if let Some(mut rx) = mem2_collect::service::install_log_layer() {
                let tx = app.state::<AppState>().log_tx.clone();
                tauri::async_runtime::spawn(async move {
                    while let Some(line) = rx.recv().await {
                        let _ = tx.send(json!({"kind": "log", "line": line}).to_string());
                    }
                });
            }

            setup_tray(app.handle(), app.state::<AppState>().inner().clone())?;
            // Keep the tray toggle label in sync even when the daemon
            // starts/stops outside the tray menu (UI buttons, exit).
            let watcher_state = app.state::<AppState>().inner().clone();
            tauri::async_runtime::spawn(async move {
                let mut last_running: Option<bool> = None;
                loop {
                    let running = daemon_is_running(watcher_state.inner.as_ref()).await;
                    if last_running != Some(running) {
                        last_running = Some(running);
                        set_tray_toggle_label(&watcher_state.inner, running);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close-to-tray: collecting continues in the background;
            // quit from the tray menu.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(e) = window.hide() {
                    tracing::warn!(error = %e, "failed to hide window on close-to-tray");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_config,
            save_config,
            get_config_text,
            save_config_text,
            run_check,
            set_server_api_key,
            restart_app,
            run_once,
            capture_path,
            source_previews,
            config_schema,
            subscribe_logs,
            start_daemon,
            stop_daemon,
            daemon_status,
            client_search,
            client_list_documents,
            client_list_categories,
            client_get_document,
            client_get_related,
            client_delete_document,
            client_create_document
        ])
        .run(tauri::generate_context!())
        .expect("error while running mem2-collect GUI");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_config_path(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("mem2-gui-test-{}-{tag}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("collector.yaml")
    }

    fn write_existing(path: &Path, yaml: &str) {
        std::fs::write(path, yaml).unwrap();
    }

    fn redacted_form(yaml: &str) -> Value {
        let config = Config::parse_unresolved(yaml).unwrap();
        redacted_config_value(&config).unwrap()
    }

    const TOKEN_YAML: &str =
        "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources: []\n";

    #[test]
    fn literal_token_survives_form_round_trip() {
        let path = temp_config_path("token");
        write_existing(&path, TOKEN_YAML);
        let form = redacted_form(TOKEN_YAML);
        assert_eq!(form["server"]["token"], Value::Null);
        assert_eq!(form["server"]["__tokenLiteralSet"], Value::Bool(true));
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.server.token.as_deref(), Some("secret-token"));
    }

    #[test]
    fn unreadable_existing_config_errors_instead_of_dropping_secrets() {
        let path = temp_config_path("garbage");
        write_existing(&path, "::: not yaml: [\n");
        let form = redacted_config_value(&Config::default()).unwrap();
        assert!(config_from_form_value(form, &path).is_err());
    }

    #[test]
    fn missing_existing_config_skips_restore() {
        let path = temp_config_path("missing");
        let form = redacted_config_value(&Config::default()).unwrap();
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.server.token, None);
    }

    #[test]
    fn imap_literal_password_restored_via_flag() {
        let yaml = "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources:\n  - name: mail\n    type: imap\n    host: imap.example.com\n    username: me@example.com\n    password: literal-pw\n";
        let path = temp_config_path("imap");
        write_existing(&path, yaml);
        let form = redacted_form(yaml);
        assert_eq!(form["sources"][0]["password"], Value::Null);
        assert_eq!(
            form["sources"][0]["__passwordLiteralSet"],
            Value::Bool(true)
        );
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(restored.sources[0].password.as_deref(), Some("literal-pw"));
    }

    #[test]
    fn pdf_passwords_blank_restored() {
        let yaml = "server:\n  url: http://127.0.0.1:8799\n  token: secret-token\nsources:\n  - name: inbox\n    type: folder\n    path: ~/Documents\n    pdf_passwords:\n      \"*.pdf\": pdfpw\n";
        let path = temp_config_path("pdfpw");
        write_existing(&path, yaml);
        let form = redacted_form(yaml);
        assert_eq!(
            form["sources"][0]["pdf_passwords"]["*.pdf"],
            Value::String(String::new())
        );
        let restored = config_from_form_value(form, &path).unwrap();
        assert_eq!(
            restored.sources[0]
                .pdf_passwords
                .get("*.pdf")
                .map(String::as_str),
            Some("pdfpw")
        );
    }

    #[test]
    fn redact_keeps_full_env_ref_but_redacts_embedded_dollar_brace() {
        let mut config = Config::default();
        config.server.token = Some("${MY_TOKEN}".to_string());
        let value = redacted_config_value(&config).unwrap();
        assert_eq!(
            value["server"]["token"],
            Value::String("${MY_TOKEN}".to_string())
        );
        assert!(value["server"].get("__tokenLiteralSet").is_none());

        config.server.token = Some("abc${DEF".to_string());
        let value = redacted_config_value(&config).unwrap();
        assert_eq!(value["server"]["token"], Value::Null);
        assert_eq!(value["server"]["__tokenLiteralSet"], Value::Bool(true));
    }

    #[test]
    fn loaded_from_draft_resolves_restored_token_and_new_url() {
        let path = temp_config_path("draft");
        write_existing(&path, TOKEN_YAML);
        let mut form = redacted_form(TOKEN_YAML);
        form["server"].as_object_mut().unwrap().insert(
            "url".to_string(),
            Value::String("http://127.0.0.1:9999".to_string()),
        );
        let loaded = loaded_from_draft(form, &path).unwrap();
        assert_eq!(loaded.token, "secret-token");
        assert_eq!(loaded.server_url, "http://127.0.0.1:9999");
    }
}
