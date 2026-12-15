//! mem2-collect desktop GUI: a thin Tauri shell around the
//! `mem2-collect` library (`CollectorService`). The Svelte frontend
//! edits a redacted view of the YAML config; resolved secret values
//! never round-trip to JavaScript (password fields are masked and a
//! blank means "keep what's in the file"), and the raw-YAML view reads
//! and writes the config file verbatim so hand-edited comments survive.

mod commands;
mod config_file;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mem2_collect::service::{CollectorService, ServiceEvent};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::Manager;
use tauri::async_runtime::JoinHandle;
use tokio::sync::{Mutex, broadcast, watch};

use crate::config_file::require_config_file;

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
    pub(crate) fn msg(message: impl Into<String>) -> Self {
        Self {
            kind: "error",
            message: message.into(),
            path: None,
        }
    }

    pub(crate) fn busy(message: impl Into<String>) -> Self {
        Self {
            kind: "busy",
            message: message.into(),
            path: None,
        }
    }

    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self {
            kind: "validation",
            message: message.into(),
            path: None,
        }
    }

    pub(crate) fn http(message: impl Into<String>) -> Self {
        Self {
            kind: "http",
            message: message.into(),
            path: None,
        }
    }

    pub(crate) fn io(path: &Path, e: &std::io::Error) -> Self {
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

pub(crate) type CmdResult<T> = Result<T, GuiError>;

pub(crate) struct AppInner {
    pub(crate) config_path: PathBuf,
    /// `--disable-automatic-updates` / `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`: skip the
    /// automatic startup update check this launch (a manual check
    /// from Settings still works).
    pub(crate) automatic_updates_disabled: bool,
    /// `--read-only-config` / `MEM2_GUI_READ_ONLY_CONFIG=1`: the
    /// collector config file is managed externally; the app must not
    /// edit it (save commands refuse, the UI disables its editors).
    pub(crate) config_read_only: bool,
    /// JSON stream messages (`log` / `poll-started` / `poll-finished`)
    /// fanned out to subscribed log views.
    pub(crate) log_tx: broadcast::Sender<String>,
    /// Bounded replay of recent broadcast lines, delivered to a log
    /// view when it subscribes so lines emitted before subscription
    /// (or while it was gone) are not silently lost.
    pub(crate) log_replay: Mutex<std::collections::VecDeque<String>>,
    /// Serializes one-shot runs against the daemon's lifetime.
    pub(crate) run_lock: Arc<Mutex<()>>,
    /// Cooperative cancel flag for the one-shot run currently holding
    /// `run_lock` (capture import or Collect-now): flipping it stops
    /// the collector between items.
    pub(crate) run_cancel: std::sync::Mutex<Option<watch::Sender<bool>>>,
    /// Shared HTTP client for client-proxy calls (connection/TLS reuse);
    /// config (URL/token) is still re-loaded per call so runtime key
    /// changes take effect immediately.
    pub(crate) http_client: reqwest::Client,
    pub(crate) daemon: Mutex<DaemonShared>,
    /// The tray menu's Start/Stop toggle item, once the tray is built;
    /// its label is kept in sync with the actual daemon state.
    pub(crate) tray_toggle: std::sync::Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
}

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) inner: Arc<AppInner>,
}

impl std::ops::Deref for AppState {
    type Target = AppInner;

    fn deref(&self) -> &AppInner {
        &self.inner
    }
}

#[derive(Default)]
pub(crate) struct DaemonShared {
    pub(crate) shutdown: Option<watch::Sender<bool>>,
    pub(crate) handle: Option<JoinHandle<anyhow::Result<()>>>,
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

pub(crate) fn event_sink(tx: broadcast::Sender<String>) -> impl FnMut(ServiceEvent) {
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

pub(crate) async fn daemon_is_running(inner: &AppInner) -> bool {
    let daemon = inner.daemon.lock().await;
    daemon
        .handle
        .as_ref()
        .is_some_and(|handle| !handle.inner().is_finished())
}

pub(crate) async fn start_daemon_inner(inner: &AppInner, dry_run: bool) -> CmdResult<()> {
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

pub(crate) async fn stop_daemon_inner(inner: &AppInner) -> CmdResult<()> {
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

/// Pure launch-flag test behind [`launch_flag`]: the flag is present
/// in argv, or the env fallback parses as truthy (`1`/`true`/`yes`,
/// case-insensitive). Kept argument-based so it is unit-testable
/// without mutating process environment.
fn flag_enabled(args: &[String], flag: &str, env_value: Option<&str>) -> bool {
    args.iter().any(|a| a == flag)
        || matches!(
            env_value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
            Some("1" | "true" | "yes")
        )
}

/// A boolean launch option: a CLI flag, or the env fallback for
/// launchers that cannot pass args (desktop entries, autostart).
fn launch_flag(flag: &str, env_var: &str) -> bool {
    flag_enabled(
        &std::env::args().collect::<Vec<_>>(),
        flag,
        std::env::var(env_var).ok().as_deref(),
    )
}

/// Whether closing the main window should quit the app instead of
/// hiding it to the tray (`--quit-on-close`, or the
/// `MEM2_GUI_QUIT_ON_CLOSE=1` fallback for launchers that cannot pass
/// args). For running the GUI as a plain foreground app with no tray
/// presence and no background polling after the window closes; the
/// daemon is drained before exit, exactly like the tray Quit item.
fn quit_on_close() -> bool {
    launch_flag("--quit-on-close", "MEM2_GUI_QUIT_ON_CLOSE")
}

/// Whether automatic app-update checks are disabled for this launch
/// (`--disable-automatic-updates` / `MEM2_GUI_DISABLE_AUTOMATIC_UPDATES=1`): no startup
/// release check, but a manual check (and download) from Settings
/// remains available. For packaged/managed installs where updates
/// normally arrive through the package manager instead of the
/// in-app updater.
fn automatic_updates_disabled() -> bool {
    launch_flag(
        "--disable-automatic-updates",
        "MEM2_GUI_DISABLE_AUTOMATIC_UPDATES",
    )
}

/// Whether the collector config is read-only for this launch
/// (`--read-only-config` / `MEM2_GUI_READ_ONLY_CONFIG=1`): the file
/// is managed externally (e.g. generated by the NixOS module into
/// the read-only store), so the app disables its config editors and
/// the save commands refuse to write it.
fn config_read_only() -> bool {
    launch_flag("--read-only-config", "MEM2_GUI_READ_ONLY_CONFIG")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let (log_tx, _) = broadcast::channel::<String>(1024);
    let config_path = mem2_collect::service::default_config_path();
    let state = AppState {
        inner: Arc::new(AppInner {
            config_path,
            automatic_updates_disabled: automatic_updates_disabled(),
            config_read_only: config_read_only(),
            log_tx,
            log_replay: Mutex::new(std::collections::VecDeque::new()),
            run_lock: Arc::new(Mutex::new(())),
            run_cancel: std::sync::Mutex::new(None),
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
        .plugin(tauri_plugin_opener::init())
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
            // the flag still surface it via show_main_window. In
            // quit-on-close mode there is no tray to hide to, so
            // --hidden is ignored and the window always shows.
            if (quit_on_close() || !std::env::args().any(|a| a == "--hidden"))
                && let Some(window) = app.handle().get_webview_window("main")
            {
                let _ = window.show();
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

            if !quit_on_close() {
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
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Close-to-tray: collecting continues in the background;
            // quit from the tray menu. In quit-on-close mode there is
            // no tray: drain polling (as the tray Quit item does) and
            // exit instead.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if quit_on_close() {
                    let app = window.app_handle().clone();
                    let inner = app.state::<AppState>().inner().clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = stop_daemon_inner(&inner).await;
                        app.exit(0);
                    });
                } else if let Err(e) = window.hide() {
                    tracing::warn!(error = %e, "failed to hide window on close-to-tray");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::get_config,
            commands::save_config,
            commands::get_config_text,
            commands::save_config_text,
            commands::run_check,
            commands::set_server_api_key,
            commands::restart_app,
            commands::run_once,
            commands::capture_path,
            commands::cancel_run,
            commands::source_previews,
            commands::config_schema,
            commands::subscribe_logs,
            commands::start_daemon,
            commands::stop_daemon,
            commands::daemon_status,
            commands::client_search,
            commands::client_discover,
            commands::client_list_documents,
            commands::client_list_categories,
            commands::client_get_document,
            commands::client_get_related,
            commands::client_delete_document,
            commands::client_bulk_documents,
            commands::client_create_document,
            commands::write_pending_capture,
            commands::read_pending_capture,
            commands::clear_pending_capture,
            commands::open_collected_file
        ])
        .run(tauri::generate_context!())
        .expect("error while running mem2-collect GUI");
}

#[cfg(test)]
mod tests {
    use super::flag_enabled;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn flag_present_in_argv_enables() {
        assert!(flag_enabled(
            &args(&["mem2-collect-gui", "--disable-automatic-updates"]),
            "--disable-automatic-updates",
            None
        ));
        assert!(flag_enabled(
            &args(&["--read-only-config"]),
            "--read-only-config",
            Some("0")
        ));
    }

    #[test]
    fn truthy_env_enables_and_other_values_do_not() {
        for value in ["1", "true", "TRUE", " yes "] {
            assert!(
                flag_enabled(&args(&[]), "--quit-on-close", Some(value)),
                "{value:?} should enable"
            );
        }
        for value in ["0", "false", "no", "", "2"] {
            assert!(
                !flag_enabled(&args(&[]), "--quit-on-close", Some(value)),
                "{value:?} should not enable"
            );
        }
        assert!(!flag_enabled(&args(&[]), "--quit-on-close", None));
    }

    #[test]
    fn unrelated_args_do_not_enable() {
        assert!(!flag_enabled(
            &args(&["--hidden", "--quit-on-closex"]),
            "--quit-on-close",
            None
        ));
    }
}
