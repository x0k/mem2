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
use tokio::sync::{Mutex, OwnedMutexGuard, broadcast, watch};

type CmdResult<T> = Result<T, String>;

struct AppInner {
    config_path: PathBuf,
    /// JSON stream messages (`log` / `poll-started` / `poll-finished`)
    /// fanned out to subscribed log views.
    log_tx: broadcast::Sender<String>,
    /// Serializes one-shot runs against the daemon's lifetime.
    run_lock: Arc<Mutex<()>>,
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
    // Held for the daemon's lifetime so run_once/capture_path block
    // (and report the daemon as busy) instead of racing its state file.
    _run_guard: Option<OwnedMutexGuard<()>>,
}

fn broadcast(state: &AppInner, value: &Value) {
    let _ = state.log_tx.send(value.to_string());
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
    let guard = inner
        .run_lock
        .clone()
        .try_lock_owned()
        .map_err(|_| "collector is busy (daemon already running or a run in progress)")?;
    let mut daemon = inner.daemon.lock().await;
    if daemon
        .handle
        .as_ref()
        .is_some_and(|handle| !handle.inner().is_finished())
    {
        return Err("collector daemon is already running".into());
    }
    let service = CollectorService::from_config_path(&inner.config_path, dry_run)
        .map_err(|e| format!("{e:#}"))?;
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let mut sink = event_sink(inner.log_tx.clone());
    let handle = tauri::async_runtime::spawn(async move {
        let mut service = service;
        service.run_daemon(&mut shutdown_rx, &mut sink).await
    });
    daemon.shutdown = Some(shutdown_tx);
    daemon.handle = Some(handle);
    daemon._run_guard = Some(guard);
    Ok(())
}

async fn stop_daemon_inner(inner: &AppInner) -> CmdResult<()> {
    let daemon = inner.daemon.lock().await;
    if let Some(tx) = &daemon.shutdown {
        let _ = tx.send(true);
    }
    Ok(())
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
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
fn redacted_config_value(config: &Config) -> Value {
    let mut value = serde_json::to_value(config).expect("config serializes");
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
    value
}

fn redact_literal(obj: &mut Map<String, Value>, key: &str, flag: &str) {
    let is_literal = obj
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|v| !v.contains("${"));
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

/// Reattach secrets that the form view redacted: literal token /
/// passwords flagged `__…LiteralSet` and blanked `pdf_passwords`
/// entries are restored from the existing (unresolved) file config,
/// matched by source index, then by name.
fn restore_redacted_secrets(incoming: &mut Config, existing: &Config) {
    if incoming.server.token_env.is_some() {
        // token_env wins at load; a literal is only restored when the
        // form has no env spelling (mirrors Config::load precedence).
        if incoming.server.token.is_none() && existing.server.token_env.is_none() {
            incoming.server.token.clone_from(&existing.server.token);
        }
    }
    for (i, src) in incoming.sources.iter_mut().enumerate() {
        let prior = existing
            .sources
            .iter()
            .find(|p| p.name == src.name && src.name.is_some())
            .or_else(|| existing.sources.get(i));
        let Some(prior) = prior else { continue };
        if src.password_env.is_some() && src.password.is_none() && prior.password_env.is_none() {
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
    let config = load_or_default_config(&state.config_path).map_err(|e| format!("{e:#}"))?;
    Ok(ConfigView {
        config: redacted_config_value(&config),
    })
}

#[tauri::command]
async fn save_config(state: tauri::State<'_, AppState>, config: Value) -> CmdResult<ConfigView> {
    let mut value = config;
    let had_token_flag = value
        .get("server")
        .and_then(|s| s.get("__tokenLiteralSet"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    strip_dunder_flags(&mut value);
    let mut incoming: Config =
        serde_json::from_value(value).map_err(|e| format!("invalid config from form: {e}"))?;

    // Secrets the form never saw must survive a form save.
    if let Ok(text) = std::fs::read_to_string(&state.config_path)
        && let Ok(existing) = Config::parse_unresolved(&text)
    {
        if had_token_flag && incoming.server.token.is_none() {
            incoming.server.token = existing.server.token.clone();
        }
        restore_redacted_secrets(&mut incoming, &existing);
    }

    let base_dir = state
        .config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    incoming
        .validate_for_edit(&base_dir)
        .map_err(|e| format!("{e:#}"))?;
    let yaml = incoming.to_yaml().map_err(|e| format!("{e:#}"))?;
    if let Some(parent) = state.config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{e:#}"))?;
    }
    std::fs::write(&state.config_path, yaml).map_err(|e| format!("{e:#}"))?;
    get_config(state).await
}

#[tauri::command]
async fn get_config_text(state: tauri::State<'_, AppState>) -> CmdResult<String> {
    if !state.config_path.exists() {
        return Ok(String::new());
    }
    std::fs::read_to_string(&state.config_path)
        .map_err(|e| format!("read {}: {e:#}", state.config_path.display()))
}

#[tauri::command]
async fn save_config_text(
    state: tauri::State<'_, AppState>,
    text: String,
) -> CmdResult<ConfigView> {
    let base_dir = state
        .config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut config = Config::parse_unresolved(&text).map_err(|e| format!("{e:#}"))?;
    config
        .validate_for_edit(&base_dir)
        .map_err(|e| format!("{e:#}"))?;
    if let Some(parent) = state.config_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{e:#}"))?;
    }
    std::fs::write(&state.config_path, text).map_err(|e| format!("{e:#}"))?;
    get_config(state).await
}

/// Resolve a form draft into a fully loaded config for checking, without
/// writing it to disk: flags stripped and secrets the form never saw
/// restored from the file on disk (mirroring `save_config`), then the
/// saveable YAML is re-loaded so `*_env` references resolve again. This
/// lets test buttons check the values on screen — including before a
/// config file exists at all (first-run wizard) — without persisting edits.
fn loaded_from_draft(value: Value, config_path: &Path) -> CmdResult<mem2_collect::config::Loaded> {
    let mut value = value;
    let had_token_flag = value
        .get("server")
        .and_then(|s| s.get("__tokenLiteralSet"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    strip_dunder_flags(&mut value);
    let mut incoming: Config =
        serde_json::from_value(value).map_err(|e| format!("invalid config from form: {e}"))?;
    if let Ok(text) = std::fs::read_to_string(config_path)
        && let Ok(existing) = Config::parse_unresolved(&text)
    {
        if had_token_flag && incoming.server.token.is_none() {
            incoming.server.token = existing.server.token.clone();
        }
        restore_redacted_secrets(&mut incoming, &existing);
    }
    let yaml = incoming.to_yaml().map_err(|e| format!("{e:#}"))?;
    Config::load_from_str(&yaml, config_path).map_err(|e| format!("{e:#}"))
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
        None => Config::load(&path).map_err(|e| format!("{e:#}")),
    })
    .await
    .map_err(|e| format!("{e:#}"))??;
    Ok(CollectorService::run_checks(&loaded).await)
}

/// Store (or, with an empty key, delete) the server API key in the OS
/// keyring. The value never touches the config file; config loads fall
/// back to the keyring entry (see `load_from_str`), so it takes effect
/// on the next check/run without restarting the app or the daemon.
#[tauri::command]
async fn set_server_api_key(key: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = key.trim();
        if key.is_empty() {
            mem2_collect::config::keyring_delete_token()
        } else {
            mem2_collect::config::keyring_set_token(key)
        }
        .map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| format!("{e:#}"))?
}

#[tauri::command]
async fn run_once(
    state: tauri::State<'_, AppState>,
    dry_run: bool,
) -> CmdResult<Vec<mem2_collect::service::SourceOutcome>> {
    require_config_file(state.inner.as_ref())?;
    let _guard = state.run_lock.clone().lock_owned().await;
    let mut service = CollectorService::from_config_path(&state.config_path, dry_run)
        .map_err(|e| format!("{e:#}"))?;
    let mut sink = event_sink(state.log_tx.clone());
    service
        .run_once(&mut sink)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn capture_path(
    state: tauri::State<'_, AppState>,
    path: String,
    dry_run: bool,
) -> CmdResult<mem2_collect::service::SourceOutcome> {
    require_config_file(state.inner.as_ref())?;
    let _guard = state.run_lock.clone().lock_owned().await;
    let mut service = CollectorService::from_config_path(&state.config_path, dry_run)
        .map_err(|e| format!("{e:#}"))?;
    let mut sink = event_sink(state.log_tx.clone());
    service
        .capture_once(Path::new(&path), &mut sink)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourcePreview {
    name: String,
    items: u64,
    latest_mtime_secs: f64,
    samples: Vec<String>,
}

/// Per-source preview data from the collector state file (item counts,
/// latest item mtimes, a few sample external ids), for display on the
/// Sources cards. The state path is resolved from the *unresolved*
/// config, so this works even when secret env vars are unset or a
/// source folder is temporarily missing.
/// The collector config JSON Schema (same document
/// `mem2-collect --print-schema` emits), for the Raw config reference
/// panel. Static per binary build — no config file involved.
#[tauri::command]
async fn config_schema() -> CmdResult<String> {
    mem2_collect::config::json_schema().map_err(|e| format!("{e:#}"))
}

#[tauri::command]
async fn source_previews(state: tauri::State<'_, AppState>) -> CmdResult<Vec<SourcePreview>> {
    require_config_file(state.inner.as_ref())?;
    let path = state.config_path.clone();
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<Vec<SourcePreview>> {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{e:#}"))?;
        let cfg = Config::parse_unresolved(&text).map_err(|e| format!("{e:#}"))?;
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
        let loaded = mem2_collect::state::State::load(&state_path).map_err(|e| format!("{e:#}"))?;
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
    .map_err(|e| format!("{e:#}"))?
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
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(message) => {
                    if on_message.send(message).is_err() {
                        break;
                    }
                }
                // Fell behind during a verbose poll: skip ahead instead
                // of losing the log view.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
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
        .map_err(|e| format!("{e:#}"))?
        .map_err(|e| format!("{e:#}"))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .user_agent("mem2-collect-gui")
        .build()
        .map_err(|e| format!("{e:#}"))?;
    Ok((loaded.server_url, loaded.token, client))
}

fn client_url(base: &str, segments: &[&str]) -> CmdResult<reqwest::Url> {
    let mut url = reqwest::Url::parse(&format!("{}/", base.trim_end_matches('/')))
        .map_err(|e| format!("invalid server URL {base:?}: {e}"))?;
    url.path_segments_mut()
        .map_err(|_| format!("server URL cannot be a base: {base:?}"))?
        .extend(segments.iter().copied());
    Ok(url)
}

fn query_pairs(query: &Value) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let Some(obj) = query.as_object() else {
        return pairs;
    };
    for (key, value) in obj {
        match value {
            Value::Null => {}
            Value::String(s) => pairs.push((key.clone(), s.clone())),
            Value::Number(n) => pairs.push((key.clone(), n.to_string())),
            Value::Bool(b) => pairs.push((key.clone(), b.to_string())),
            Value::Array(items) => {
                for item in items {
                    if let Some(s) = item.as_str() {
                        pairs.push((key.clone(), s.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    pairs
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
    let resp = req.send().await.map_err(|e| format!("{e:#}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("{e:#}"))?;
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| text.chars().take(300).collect::<String>());
        return Err(format!("HTTP {status}: {detail}"));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON from server: {e}"))
}

#[tauri::command]
async fn client_health(state: tauri::State<'_, AppState>) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::GET,
        &["health"],
        Vec::new(),
        None,
        None,
    )
    .await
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
    let pairs = query_pairs(&query);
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
    if let Ok(slot) = inner.tray_toggle.lock()
        && let Some(item) = &*slot
    {
        let _ = item.set_text(if running {
            "Stop polling"
        } else {
            "Start polling"
        });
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
    if let Ok(mut slot) = tray_state.tray_toggle.lock() {
        *slot = Some(toggle_item.clone());
    }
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
            "quit" => app.exit(0),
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
            run_lock: Arc::new(Mutex::new(())),
            daemon: Mutex::new(DaemonShared::default()),
            tray_toggle: std::sync::Mutex::new(None),
        }),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .manage(state)
        .setup(|app| {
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
                let _ = window.hide();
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
            run_once,
            capture_path,
            source_previews,
            config_schema,
            subscribe_logs,
            start_daemon,
            stop_daemon,
            daemon_status,
            client_health,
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
