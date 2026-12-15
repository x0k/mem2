//! Tauri command surface: the collector commands the Svelte frontend
//! calls (config, check, run-once, capture, previews, daemon control,
//! log subscription) and the client API proxy that forwards search /
//! document requests to the mem2 server with the bearer token resolved
//! here, never in JavaScript.

use std::path::{Path, PathBuf};

use mem2_collect::config::Config;
use mem2_collect::service::CollectorService;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::ipc::Channel;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::broadcast;

use crate::config_file::{
    config_base_dir, config_from_form_value, load_or_default_config, loaded_from_draft,
    persist_config_text, redacted_config_value, require_config_file,
};
use crate::{
    AppInner, AppState, CmdResult, GuiError, daemon_is_running, event_sink, start_daemon_inner,
    stop_daemon_inner,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppInfo {
    config_path: String,
    config_exists: bool,
    platform: String,
    daemon_running: bool,
    /// Launched with `--disable-automatic-updates` (see `lib.rs`): the frontend
    /// skips the automatic startup check (manual checks still work).
    automatic_updates_disabled: bool,
    /// Launched with `--read-only-config` (see `lib.rs`): config
    /// editors are disabled and save commands refuse to write.
    config_read_only: bool,
}

#[tauri::command]
pub(crate) async fn app_info(state: tauri::State<'_, AppState>) -> CmdResult<AppInfo> {
    Ok(AppInfo {
        config_path: state.config_path.display().to_string(),
        config_exists: state.config_path.exists(),
        // Normalized to the frontend Platform union; "other" = unsupported OS.
        platform: match std::env::consts::OS {
            "windows" => "windows",
            "macos" => "macos",
            "linux" => "linux",
            _ => "other",
        }
        .to_string(),
        daemon_running: daemon_is_running(state.inner.as_ref()).await,
        automatic_updates_disabled: state.automatic_updates_disabled,
        config_read_only: state.config_read_only,
    })
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    config: Value,
}

#[tauri::command]
pub(crate) async fn get_config(state: tauri::State<'_, AppState>) -> CmdResult<ConfigView> {
    let path = state.config_path.clone();
    let value = tauri::async_runtime::spawn_blocking(move || {
        let config = load_or_default_config(&path).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        redacted_config_value(&config)
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    Ok(ConfigView { config: value })
}

/// Refuse config writes when launched `--read-only-config`: the file
/// is managed externally, so the app must never overwrite it even if
/// a stale UI somehow offers Save.
fn require_config_writable(state: &crate::AppInner) -> CmdResult<()> {
    if state.config_read_only {
        return Err(GuiError::msg(
            "config is read-only (launched with --read-only-config); edit the config file directly",
        ));
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn save_config(
    state: tauri::State<'_, AppState>,
    config: Value,
) -> CmdResult<ConfigView> {
    require_config_writable(state.inner.as_ref())?;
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
pub(crate) async fn get_config_text(state: tauri::State<'_, AppState>) -> CmdResult<String> {
    if !state.config_path.exists() {
        return Ok(String::new());
    }
    std::fs::read_to_string(&state.config_path).map_err(|e| GuiError::io(&state.config_path, &e))
}

#[tauri::command]
pub(crate) async fn save_config_text(
    state: tauri::State<'_, AppState>,
    text: String,
) -> CmdResult<ConfigView> {
    require_config_writable(state.inner.as_ref())?;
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

#[tauri::command]
pub(crate) async fn run_check(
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

/// Relaunch the app in place after an updater install (the frontend
/// calls this once downloadAndInstall completes).
#[tauri::command]
pub(crate) fn restart_app(app: tauri::AppHandle) {
    app.restart();
}

/// Store (or, with an empty key, delete) the server API key in the OS
/// keyring. The value never touches the config file; config loads fall
/// back to the keyring entry (see `load_from_str`), so it takes effect
/// on the next check/run without restarting the app or the daemon.
#[tauri::command]
pub(crate) async fn set_server_api_key(key: String) -> CmdResult<()> {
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

/// Register the cooperative-cancel flag for the one-shot run about to
/// start (the caller holds `run_lock`, so at most one is live) and
/// hand out the receiver to install on the service. `cancel_run`
/// flips it; source loops stop between items.
fn begin_run_cancel(inner: &AppInner) -> tokio::sync::watch::Receiver<bool> {
    let (tx, rx) = tokio::sync::watch::channel(false);
    if let Ok(mut slot) = inner.run_cancel.lock() {
        *slot = Some(tx);
    }
    rx
}

fn end_run_cancel(inner: &AppInner) {
    if let Ok(mut slot) = inner.run_cancel.lock() {
        *slot = None;
    }
}

/// Ask the currently running one-shot import/run to stop after the
/// item in flight (no-op when nothing is running).
#[tauri::command]
pub(crate) async fn cancel_run(state: tauri::State<'_, AppState>) -> CmdResult<()> {
    if let Ok(slot) = state.run_cancel.lock()
        && let Some(tx) = slot.as_ref()
    {
        let _ = tx.send(true);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn run_once(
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
    service.set_cancel(begin_run_cancel(state.inner.as_ref()));
    let result = service.run_once(&mut sink).await;
    end_run_cancel(state.inner.as_ref());
    result.map_err(|e| GuiError::msg(format!("{e:#}")))
}

#[tauri::command]
pub(crate) async fn capture_path(
    state: tauri::State<'_, AppState>,
    path: String,
    dry_run: bool,
    fetch_subtitles: bool,
    fallback_metadata: bool,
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
    service.set_cancel(begin_run_cancel(state.inner.as_ref()));
    let result = service
        .capture_once(
            Path::new(&path),
            fetch_subtitles,
            fallback_metadata,
            &mut sink,
        )
        .await;
    end_run_cancel(state.inner.as_ref());
    result.map_err(|e| GuiError::msg(format!("{e:#}")))
}

/// An in-flight Capture-page import, persisted next to the collector
/// config so a quit/upgrade mid-import resumes on next launch
/// instead of losing the selection: the store writes it when an
/// import starts, clears it on success or explicit cancel, and
/// re-runs it after load (checkpointed entries skip via collector
/// state). A missing/corrupt file reads as none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingCapture {
    pub paths: Vec<String>,
    pub dry_run: bool,
    pub fetch_subtitles: bool,
    pub fallback_metadata: bool,
}

fn pending_capture_path(config_path: &Path) -> PathBuf {
    match config_path.parent() {
        Some(dir) => dir.join("pending-capture.json"),
        None => PathBuf::from("pending-capture.json"),
    }
}

fn write_pending_capture_file(path: &Path, pending: &PendingCapture) -> CmdResult<()> {
    let json =
        serde_json::to_string_pretty(pending).map_err(|e| GuiError::msg(format!("{e:#}")))?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| GuiError::io(parent, &e))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| GuiError::io(&tmp, &e))?;
    std::fs::rename(&tmp, path).map_err(|e| GuiError::io(path, &e))?;
    Ok(())
}

fn read_pending_capture_file(path: &Path) -> Option<PendingCapture> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn clear_pending_capture_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[tauri::command]
pub(crate) async fn write_pending_capture(
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
    dry_run: bool,
    fetch_subtitles: bool,
    fallback_metadata: bool,
) -> CmdResult<()> {
    require_config_file(state.inner.as_ref())?;
    let path = pending_capture_path(Path::new(&state.config_path));
    write_pending_capture_file(
        &path,
        &PendingCapture {
            paths,
            dry_run,
            fetch_subtitles,
            fallback_metadata,
        },
    )
}

#[tauri::command]
pub(crate) async fn read_pending_capture(
    state: tauri::State<'_, AppState>,
) -> CmdResult<Option<PendingCapture>> {
    let path = pending_capture_path(Path::new(&state.config_path));
    Ok(read_pending_capture_file(&path))
}

#[tauri::command]
pub(crate) async fn clear_pending_capture(state: tauri::State<'_, AppState>) -> CmdResult<()> {
    let path = pending_capture_path(Path::new(&state.config_path));
    clear_pending_capture_file(&path);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourcePreview {
    name: String,
    items: u64,
    latest_mtime_secs: f64,
    samples: Vec<String>,
    /// The source's local path exactly as written in the config file,
    /// so the UI can tell whether the form has since edited it (an
    /// unsaved edit makes `error` stale — it describes the saved path).
    path: Option<String>,
    /// Local path problem (e.g. the source folder was moved), if any.
    /// Reported per source instead of failing the whole preview, so the
    /// Sources cards can show it where it belongs.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// The collector config JSON Schema (same document
/// `mem2-collect --print-schema` emits), for the Raw config reference
/// panel. Static per binary build — no config file involved.
#[tauri::command]
pub(crate) async fn config_schema() -> CmdResult<String> {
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
/// source folder is temporarily missing; a missing local path is
/// reported in the preview's `error` field instead of failing here.
#[tauri::command]
pub(crate) async fn source_previews(
    state: tauri::State<'_, AppState>,
) -> CmdResult<Vec<SourcePreview>> {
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
                let error = src.local_path_error(&base_dir);
                let path = src.path.as_ref().map(|p| p.to_string_lossy().into_owned());
                let Some(source_state) = loaded.sources.get(&name) else {
                    return SourcePreview {
                        name,
                        items: 0,
                        latest_mtime_secs: 0.0,
                        samples: Vec::new(),
                        path,
                        error,
                    };
                };
                let mut by_mtime: Vec<(&String, i128)> = source_state
                    .files
                    .iter()
                    .map(|(external_id, file)| (external_id, file.mtime_ns))
                    .collect();
                by_mtime.sort_by_key(|a| std::cmp::Reverse(a.1));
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
                    path,
                    error,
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
pub(crate) async fn subscribe_logs(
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
pub(crate) async fn start_daemon(
    state: tauri::State<'_, AppState>,
    dry_run: bool,
) -> CmdResult<()> {
    start_daemon_inner(state.inner.as_ref(), dry_run).await
}

#[tauri::command]
pub(crate) async fn stop_daemon(state: tauri::State<'_, AppState>) -> CmdResult<()> {
    stop_daemon_inner(state.inner.as_ref()).await
}

#[tauri::command]
pub(crate) async fn daemon_status(state: tauri::State<'_, AppState>) -> CmdResult<bool> {
    Ok(daemon_is_running(state.inner.as_ref()).await)
}

// ---------------------------------------------------------------------------
// Client API proxy: the client pages (search / documents / capture) call
// the mem2 server through these commands. The bearer token is resolved
// here from the collector config (server connection only — sources are
// not validated, so a moved source folder cannot break search) and
// never crosses to JavaScript — the frontend sends request shapes and
// receives response JSON passed through as `serde_json::Value`.
// ---------------------------------------------------------------------------

async fn loaded_client(state: &AppState) -> CmdResult<(String, String, reqwest::Client)> {
    require_config_file(state.inner.as_ref())?;
    let path = state.config_path.clone();
    // Server connection only: parse unresolved and resolve URL/token, so
    // an invalid collector source (e.g. a moved folder) cannot break the
    // read-only client pages. Full validation stays with the collector
    // paths (check / run-once / daemon), where it belongs.
    let (server_url, token) = tauri::async_runtime::spawn_blocking(move || {
        let text = std::fs::read_to_string(&path).map_err(|e| GuiError::io(&path, &e))?;
        let mut config =
            Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        config
            .resolve_server_connection()
            .map_err(|e| GuiError::msg(format!("{e:#}")))
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    if let Ok(url) = reqwest::Url::parse(&server_url)
        && url.scheme() == "http"
        && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"))
    {
        tracing::warn!(
            url = %server_url,
            "sending the API key over plaintext HTTP to a non-loopback host"
        );
    }
    Ok((server_url, token, state.http_client.clone()))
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
pub(crate) async fn client_search(
    state: tauri::State<'_, AppState>,
    body: Value,
) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::POST,
        &["api", "v1", "search"],
        Vec::new(),
        Some(body),
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_discover(
    state: tauri::State<'_, AppState>,
    body: Value,
) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::POST,
        &["api", "v1", "discover"],
        Vec::new(),
        Some(body),
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_list_documents(
    state: tauri::State<'_, AppState>,
    query: Value,
) -> CmdResult<Value> {
    let pairs = query_pairs(&query)?;
    client_request(
        &state,
        reqwest::Method::GET,
        &["api", "v1", "documents"],
        pairs,
        None,
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_list_categories(state: tauri::State<'_, AppState>) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::GET,
        &["api", "v1", "categories"],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_get_document(
    state: tauri::State<'_, AppState>,
    id: String,
) -> CmdResult<Value> {
    if id.trim().is_empty() {
        return Err("document id is required".into());
    }
    client_request(
        &state,
        reqwest::Method::GET,
        &["api", "v1", "documents", &id],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_get_related(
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
        &["api", "v1", "documents", &id, "related"],
        query,
        None,
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_delete_document(
    state: tauri::State<'_, AppState>,
    id: String,
) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::DELETE,
        &["api", "v1", "documents", &id],
        Vec::new(),
        None,
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_bulk_documents(
    state: tauri::State<'_, AppState>,
    body: Value,
) -> CmdResult<Value> {
    client_request(
        &state,
        reqwest::Method::POST,
        &["api", "v1", "documents", "bulk"],
        Vec::new(),
        Some(body),
        None,
    )
    .await
}

#[tauri::command]
pub(crate) async fn client_create_document(
    state: tauri::State<'_, AppState>,
    mut body: Value,
    idempotency_key: Option<String>,
) -> CmdResult<Value> {
    with_url_external_id(&mut body);
    client_request(
        &state,
        reqwest::Method::POST,
        &["api", "v1", "documents"],
        Vec::new(),
        Some(body),
        idempotency_key,
    )
    .await
}

/// Manual-capture identity: when the client supplied a URL but no
/// `external_id`, derive the identity from the canonicalised URL (the
/// shared `urlcanon` crate, same as the extension's auto-capture), so
/// pasting the same page again updates the same memory instead of
/// creating a second one. An explicit `external_id` always wins, and
/// a URL that does not canonicalise falls back to its raw text — the
/// same fallback the extension uses. The stored `url` itself is never
/// rewritten: it stays provenance, exactly as sent.
fn with_url_external_id(body: &mut Value) {
    let Some(obj) = body.as_object_mut() else {
        return;
    };
    let has_external = obj
        .get("external_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_external {
        return;
    }
    let Some(url) = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(ToString::to_string)
    else {
        return;
    };
    let external_id = urlcanon::canonicalize(&url).unwrap_or(url);
    obj.insert("external_id".to_string(), Value::String(external_id));
}

/// Resolve a collected file's `external_id`
/// (`{machine}:{prefix}:{source}:{relpath}[#pN]`) to the file on this
/// machine. The machine segment is not gated on here — the button is
/// shown from local-config knowledge, and this resolution is the real
/// check: the source must exist in the local config under that name
/// and prefix, and the canonicalized file must stay inside its root.
/// Shared-filesystem setups (SMB/NFS mounts, synced folders) therefore
/// work across machines; missing or escaping paths are errors.
fn resolve_collected_file(
    external_id: &str,
    sources: &[mem2_collect::config::SourceConfig],
    config_path: &Path,
) -> CmdResult<PathBuf> {
    let base = external_id
        .rsplit_once("#p")
        .filter(|(_, tail)| !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()))
        .map(|(head, _)| head)
        .unwrap_or(external_id);
    let parts: Vec<&str> = base.splitn(4, ':').collect();
    if parts.len() < 4 {
        return Err(GuiError::validation(format!(
            "not a collected file: {external_id:?}"
        )));
    }
    let [_machine, prefix, source_name, rel] = [parts[0], parts[1], parts[2], parts[3]];
    let base_dir = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let src = sources
        .iter()
        .enumerate()
        .find(|(i, s)| {
            s.name(*i) == source_name
                && s.id_prefix
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .unwrap_or("file")
                    == prefix
        })
        .map(|(_, s)| s)
        .ok_or_else(|| {
            GuiError::validation(format!(
                "no local source named {source_name:?} for this document"
            ))
        })?;
    let root_raw = src
        .path
        .clone()
        .ok_or_else(|| GuiError::validation(format!("source {source_name:?} has no path")))?;
    let root_expanded = mem2_collect::config::expand_home(&root_raw);
    let root_joined = if root_expanded.is_absolute() {
        root_expanded
    } else {
        base_dir.join(root_expanded)
    };
    let root = root_joined
        .canonicalize()
        .map_err(|e| GuiError::io(&root_joined, &e))?;
    let target = root.join(rel);
    let canonical = target.canonicalize().map_err(|_| {
        GuiError::msg(format!(
            "collected file no longer exists on this machine: {}",
            target.display()
        ))
    })?;
    if !canonical.starts_with(&root) {
        return Err(GuiError::validation(format!(
            "collected file escapes its source folder: {external_id:?}"
        )));
    }
    if !canonical.is_file() {
        return Err(GuiError::validation(format!(
            "collected file is not a regular file: {}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

/// Open the local file a collected document came from in its default
/// app. The frontend only renders the button for documents whose
/// source exists in the local config; this re-verifies on click.
#[tauri::command]
pub(crate) async fn open_collected_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    external_id: String,
) -> CmdResult<()> {
    let config_path = state.config_path.clone();
    let resolved = tauri::async_runtime::spawn_blocking(move || {
        let text =
            std::fs::read_to_string(&config_path).map_err(|e| GuiError::io(&config_path, &e))?;
        let cfg = Config::parse_unresolved(&text).map_err(|e| GuiError::msg(format!("{e:#}")))?;
        resolve_collected_file(&external_id, &cfg.sources, &config_path)
    })
    .await
    .map_err(|e| GuiError::msg(format!("{e:#}")))??;
    app.opener()
        .open_path(resolved.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| GuiError::msg(format!("{e}")))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use tokio::sync::Mutex;

    use crate::{AppInner, AppState, DaemonShared};

    use super::loaded_client;

    fn test_state(config_path: PathBuf) -> AppState {
        AppState {
            inner: Arc::new(AppInner {
                config_path,
                automatic_updates_disabled: false,
                config_read_only: false,
                log_tx: tokio::sync::broadcast::channel(1).0,
                log_replay: Mutex::new(VecDeque::new()),
                run_lock: Arc::new(Mutex::new(())),
                run_cancel: std::sync::Mutex::new(None),
                http_client: reqwest::Client::new(),
                daemon: Mutex::new(DaemonShared::default()),
                tray_toggle: std::sync::Mutex::new(None),
            }),
        }
    }

    #[test]
    fn pending_capture_round_trips_and_clears() {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mem2-gui-pending-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = super::pending_capture_path(&dir.join("mem2-collect.yaml"));
        assert!(super::read_pending_capture_file(&path).is_none());

        let pending = super::PendingCapture {
            paths: vec!["/tmp/watch-history.json".into()],
            dry_run: false,
            fetch_subtitles: true,
            fallback_metadata: false,
        };
        super::write_pending_capture_file(&path, &pending).unwrap();
        assert_eq!(super::read_pending_capture_file(&path), Some(pending));

        super::clear_pending_capture_file(&path);
        assert!(super::read_pending_capture_file(&path).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loaded_client_ignores_missing_source_folder() {
        // Regression: a moved source folder must not break the client
        // proxy (search/documents) — it resolves the server connection
        // only, without validating collector sources.
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mem2-gui-client-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("collector.yaml");
        let yaml = format!(
            "server:\n  url: http://127.0.0.1:8799\n  token: test-token-123456\nsources:\n  - type: folder\n    path: {}\n    rules: [{{path_glob: \"*\"}}]\n",
            dir.join("moved-away").display()
        );
        std::fs::write(&config_path, yaml).unwrap();

        let state = test_state(config_path);
        let (url, token, _client) = tauri::async_runtime::block_on(loaded_client(&state)).unwrap();
        assert_eq!(url, "http://127.0.0.1:8799");
        assert_eq!(token, "test-token-123456");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_external_id_derivation() {
        use serde_json::json;

        use super::with_url_external_id;

        // Canonicalises (scheme/host case, default port, fragment) like
        // the extension's normalizedUrl, so equivalent pastes collide.
        let mut body = json!({"url": "HTTPS://Example.COM:443/Docs/#frag", "external_id": null});
        with_url_external_id(&mut body);
        assert_eq!(body["external_id"], "https://example.com/Docs/");

        // Bare host gets https, as in the shared crate.
        let mut body = json!({"url": "example.com/post/1"});
        with_url_external_id(&mut body);
        assert_eq!(body["external_id"], "https://example.com/post/1");

        // Explicit external_id always wins.
        let mut body = json!({"url": "https://example.com/x", "external_id": "notes/mine"});
        with_url_external_id(&mut body);
        assert_eq!(body["external_id"], "notes/mine");

        // Blank external_id counts as unset.
        let mut body = json!({"url": "https://example.com/x", "external_id": "  "});
        with_url_external_id(&mut body);
        assert_eq!(body["external_id"], "https://example.com/x");

        // Uncanonicalisable URL falls back to its raw text.
        let mut body = json!({"url": "not a url"});
        with_url_external_id(&mut body);
        assert_eq!(body["external_id"], "not a url");

        // No URL: body untouched (content-hash identity downstream).
        let mut body = json!({"body": "hello", "external_id": null});
        let before = body.clone();
        with_url_external_id(&mut body);
        assert_eq!(body, before);
    }

    #[test]
    fn resolve_collected_file_checks_machine_scoped_paths() {
        use mem2_collect::config::Config;

        use super::resolve_collected_file;

        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mem2-gui-open-{}-{n}", std::process::id()));
        let root = dir.join("vault");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(root.join("notes/idea.md"), "hi").unwrap();
        std::fs::write(dir.join("secret.txt"), "secret").unwrap();
        let cfg = Config::parse_unresolved(&format!(
            "sources:\n  - name: inbox\n    type: folder\n    path: {}\n",
            root.display()
        ))
        .unwrap();
        let config_path = dir.join("collector.yaml");

        // Happy path, including a split-part suffix.
        let resolved = resolve_collected_file(
            "otherbox:file:inbox:notes/idea.md#p2",
            &cfg.sources,
            &config_path,
        )
        .unwrap();
        assert!(resolved.ends_with("notes/idea.md"), "{resolved:?}");

        // Traversal out of the root is rejected even though the file exists.
        assert!(
            resolve_collected_file(
                "otherbox:file:inbox:../secret.txt",
                &cfg.sources,
                &config_path
            )
            .is_err()
        );
        // Unknown source and non-collected ids are rejected.
        assert!(
            resolve_collected_file(
                "otherbox:file:nope:notes/idea.md",
                &cfg.sources,
                &config_path
            )
            .is_err()
        );
        assert!(
            resolve_collected_file("https://example.com/x", &cfg.sources, &config_path).is_err()
        );
        // Missing file on this machine is rejected.
        assert!(
            resolve_collected_file(
                "otherbox:file:inbox:notes/gone.md",
                &cfg.sources,
                &config_path
            )
            .is_err()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
