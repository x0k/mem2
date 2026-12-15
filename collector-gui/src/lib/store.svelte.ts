// Shared reactive state and cross-route actions for the collector GUI.
//
// This module is a factory, not a singleton: it holds no module-level
// state and has no import side effects. The root layout calls
// `createAppStore` once, rooted in that component (so the queries'
// `$effect`s and the action tasks created inside live for the layout's
// lifetime), and provides the result through the typed Svelte context
// (`getApp` / `setApp` pair below). Route pages read fields through the
// returned object's
// getter properties and mutate only via its methods (nested form edits
// through the config / server-draft objects the getters return
// excepted).
//
// Everything routes need lives in the factory closure: the loaded
// config (typed to mirror the Rust
// `Config` JSON and validated by the backend on save), the raw YAML text,
// daemon/autostart status, the rolling log buffer, and the
// busy/error/notice reporting used by every view. Route pages keep only
// view-local state (expanded source cards, wizard step, log autoscroll
// element, ...).
//
// Action convention: exported methods are synchronous (void) — they run
// createTask work internally and report failures via
// recordFailure/recordLocalError. No async methods are exported; pages
// never await store actions (use callbacks/tasks instead).

import { createQuery, createTask, waitPrevious, type FailedTask } from "mem2-ui/task.svelte.js";
import { createContext } from "svelte";

import { sourcePathIsDirectory } from "#lib/collector/sourceKind";
import { m } from "#lib/paraglide/messages.js";
import {
  appInfo as fetchAppInfo,
  autostartEnabled,
  cancelRun,
  capturePath,
  checkAppUpdate,
  clearPendingCapture,
  daemonStatus,
  defaultConfig,
  downloadAppUpdate,
  getConfig as fetchConfig,
  getConfigText as fetchConfigText,
  openCollectedFile as openCollectedFileCmd,
  pickDirectory,
  pickFile,
  readPendingCapture,
  runCheck,
  runOnce,
  saveConfig,
  saveConfigText,
  setAutostart,
  setServerApiKey,
  startDaemon,
  stopDaemon,
  subscribeLogs,
  writePendingCapture,
  type AvailableUpdate,
  type CollectorConfig,
  type Platform,
  type SourceConfig,
  type SourceOutcome,
  type Stats,
} from "#lib/tauri";

// ---------------------------------------------------------------------------
// Pure stateless helpers at module level (no factory state captured).
// ---------------------------------------------------------------------------

export function errorMessage(err: unknown): string {
  if (err instanceof Error) return err.message;
  // Tauri command rejections arrive as serialized error objects.
  if (err && typeof err === "object" && "message" in err) {
    const message = (err as { message: unknown }).message;
    if (typeof message === "string") return message;
  }
  return String(err);
}

export function failureMessage(failure: FailedTask<unknown>): string {
  if (failure.reason === "error") return errorMessage(failure.error);
  if (failure.reason === "timeout") return m.store_operation_timed_out();
  return m.store_operation_aborted();
}

export function statsSummary(stats: Stats): string {
  return m.store_stats_summary({
    created: stats.created,
    updated: stats.updated,
    duplicate: stats.duplicate,
    skipped: stats.skipped,
    failed: stats.failed,
  });
}

// Plain-language counterpart for result lists (log lines keep the
// compact symbolic form above). Includes skipped, which the old
// SourcesTab-local copy dropped.
export function plainStats(stats: Stats): string {
  const parts: string[] = [];
  if (stats.created > 0) parts.push(m.store_stats_added({ count: stats.created }));
  if (stats.updated > 0) parts.push(m.store_stats_updated({ count: stats.updated }));
  if (stats.duplicate > 0) parts.push(m.store_stats_duplicate({ count: stats.duplicate }));
  if (stats.skipped > 0) parts.push(m.store_stats_skipped({ count: stats.skipped }));
  if (stats.failed > 0) parts.push(m.store_stats_failed({ count: stats.failed }));
  return parts.length > 0 ? parts.join(" · ") : m.store_stats_nothing_new();
}

export type FileCaptureResult =
  | { path: string; ok: true; outcome: SourceOutcome }
  | { path: string; ok: false; error: string };

/** Progress report from the file-capture task to its caller: which
 * file is importing now, plus its result when it settles. */
export type FileCaptureProgress = {
  currentPath: string | null;
  result?: FileCaptureResult;
};

export function connectionConfigured(cfg: CollectorConfig | null | undefined): boolean {
  return typeof cfg?.server?.url === "string" && cfg.server.url.trim() !== "";
}

export function normalizeConfig(cfg: CollectorConfig): CollectorConfig {
  const root: CollectorConfig = cfg && typeof cfg === "object" ? cfg : defaultConfig();
  if (!root.server || typeof root.server !== "object") root.server = {};
  if (!root.tools || typeof root.tools !== "object") root.tools = { stt: {}, commands: {} };
  if (!root.tools.commands || typeof root.tools.commands !== "object") root.tools.commands = {};
  if (!root.tools.stt || typeof root.tools.stt !== "object") root.tools.stt = {};
  if (!Array.isArray(root.sources)) root.sources = [];
  // Canonicalize the backend default (collector `unwrap_or(300)`) so the
  // form state has one representation of "5 minutes" — otherwise an unset
  // field (null) and an explicit 300 compare dirty against each other.
  root.interval_secs ??= 300;
  for (const src of root.sources) {
    if (!src || typeof src !== "object") continue;
    src.type ??= "folder";
    if (!Array.isArray(src.rules)) src.rules = [];
    if (!src.pdf_passwords || typeof src.pdf_passwords !== "object") src.pdf_passwords = {};
    for (const rule of src.rules) {
      if (rule && typeof rule === "object" && !Array.isArray(rule.ext)) rule.ext = [];
    }
  }
  return root;
}

export function createAppStore() {
  // Reactive variables per field/group (no single mega-object): scalar/UI
  // fields and collections are individual `$state` lets, and the config
  // group (`config`, `yamlText`, `serverDraft`) gets its own lets too.
  // `config` is typed as CollectorConfig (mirrors the Rust `Config` JSON)
  // and the backend validates it again on save.
  let config = $state<CollectorConfig | null>(null);
  let yamlText = $state("");
  // Last-saved YAML snapshot, paired with yamlText like `snapshot` pairs
  // with `config`: every load/reload/save path refreshes both together,
  // so `yamlDirty` compares editor text against what is on disk.
  let yamlSavedText = $state("");
  let serverDraft = $state({ url: "", api_key: "" });
  // Success/failure presentation derives from settlement recency:
  // onSuccess/onFailure stamp a monotonic sequence number into these
  // two records and the `notice`/`error` getters compare them.
  // Non-task errors (import validation, partial check results) are
  // recorded as synthetic failures via recordLocalError below.
  let settledSeq = 0;
  let lastSuccess = $state<{ message: string; at: number } | null>(null);
  let lastFailure = $state<{ message: string; at: number } | null>(null);
  let logLines = $state<string[]>([]);
  // Poll-driven outcomes from live daemon log events, kept only as the
  // fallback for `outcomes` while no run/import query result exists yet
  // (see the `outcomes` getter). Async-result fields that a task/query
  // already tracks (check results, daemon status, app info, busy label)
  // are derived from those objects instead of mirrored here.
  const pollOutcomes = $state<SourceOutcome[]>([]);
  // Source name → epoch ms of its last finished collection this session
  // (daemon poll-finished events and run/import query completions).
  // Drives the per-source "next check" countdown in SourcesTab.
  const lastCollectionAt = $state<Record<string, number>>({});
  let autostart = $state(false);
  let platform = $state<Platform>("other");
  // Launch flags from the backend (`--disable-automatic-updates` /
  // `--read-only-config`, also env-settable): seeded by app_info on
  // load and fixed for the app's lifetime.
  let automaticUpdatesDisabled = $state(false);
  let configReadOnly = $state(false);
  // Set when the initial config load fails; cleared on retry/success.
  // Views gate on `!config` for their loading state and use this to
  // show an error + Retry instead of spinning forever.
  let loadFailed = $state(false);
  let snapshot = $state("");
  let needsConnectionSetup = $state(false);
  // Set by the silent background update check after load; consumed by
  // the Settings update banner.
  let availableUpdate = $state<AvailableUpdate | null>(null);
  let settingsOpen = $state(false);
  let captureDrop = $state<{ paths: string[]; at: number } | null>(null);
  // Capture page file queue: deliberately factory state, not page-local —
  // navigating away and back must keep the selection, the live per-file
  // results and the busy indication (the import keeps running).
  let fileCapturePaths = $state<string[]>([]);
  let fileCaptureResults = $state<FileCaptureResult[]>([]);
  const fileCaptureOptions = $state({
    dryRun: false,
    fetchSubtitles: true,
    fallbackMetadata: false,
  });
  let fileCaptureCurrentPath = $state<string | null>(null);
  let fileCaptureError = $state("");
  // Guards the one-shot pending-capture resume after load (below).
  let pendingResumed = false;
  // Set by the setup wizard after appending a source so the Sources page
  // expands the new card on arrival (the card state itself lives there).
  let expandSourceIndex = $state<number | null>(null);

  // -------------------------------------------------------------------------
  // Internal helpers that close over factory state (factory-private; pages
  // must not import these). Pure helpers live at module level above.
  // -------------------------------------------------------------------------

  function recordSuccess(message: string | null): void {
    lastSuccess = { message: message ?? "", at: ++settledSeq };
  }

  function recordFailure(failure: FailedTask<unknown>): void {
    lastFailure = { message: failureMessage(failure), at: ++settledSeq };
  }

  function recordLocalError(message: string): void {
    lastFailure = { message, at: ++settledSeq };
  }

  // One settlement record (the newest of success/failure) plus a
  // dismissal watermark: dismissing stamps the current sequence number
  // instead of nulling one side, which would resurrect the older
  // settlement (e.g. dismissing an error re-showing the prior success).
  let dismissedSeq = $state(0);
  const settlement = $derived.by(() => {
    if (lastSuccess && lastFailure)
      return lastSuccess.at > lastFailure.at
        ? { kind: "ok" as const, ...lastSuccess }
        : { kind: "err" as const, ...lastFailure };
    if (lastSuccess) return { kind: "ok" as const, ...lastSuccess };
    if (lastFailure) return { kind: "err" as const, ...lastFailure };
    return null;
  });
  const error = $derived(
    settlement?.kind === "err" && settlement.at > dismissedSeq ? settlement.message : null,
  );
  const notice = $derived(
    settlement?.kind === "ok" && settlement.at > dismissedSeq ? settlement.message || null : null,
  );

  function appendLog(line: string): void {
    logLines.push(line);
    if (logLines.length > 600) logLines.splice(0, logLines.length - 600);
  }

  function upsertPollOutcome(outcome: SourceOutcome): void {
    const index = pollOutcomes.findIndex((o) => o.source === outcome.source);
    if (index >= 0) pollOutcomes[index] = outcome;
    else pollOutcomes.push(outcome);
  }

  function markClean(): void {
    snapshot = config ? JSON.stringify(config) : "";
  }

  async function reloadConfigAndYaml(): Promise<void> {
    const [cfgRes, text] = await Promise.all([fetchConfig(), fetchConfigText()]);
    config = normalizeConfig(cfgRes.config ?? {});
    yamlText = text;
    yamlSavedText = text;
    // Keep setup state in sync like the initial load does, so a reload
    // that changes the server URL updates the wizard/check state too.
    needsConnectionSetup = !connectionConfigured(config);
    seedServerDraft();
    markClean();
  }

  function seedServerDraft(): void {
    if (!config) return;
    serverDraft = {
      url: connectionConfigured(config) ? (config.server?.url ?? "") : "http://127.0.0.1:8799",
      api_key: "",
    };
    invalidateCheck();
  }

  function applyServerDraft(): void {
    if (!config) return;
    config.server ??= {};
    config.server.url = serverDraft.url;
    // A typed key is persisted to the keyring by the async actions; clear
    // token_env so loads fall through to it instead of hard-failing on a
    // possibly-unset env var. Blank keeps the config's existing setting.
    if (serverDraft.api_key.trim()) config.server.token_env = null;
  }

  // ---------------------------------------------------------------------------
  // Async actions as task/query instances (createTask/createQuery from
  // mem2-ui). Each action takes its busy label as its first argument (the
  // `busy` getter derives the label from the first processing action's
  // args), uses `waitPrevious` (a second invocation while one is running
  // is dropped, matching the old busy-disabling of the buttons), and
  // carries an explicit generous timeout because the backend calls
  // underneath can legitimately take minutes. `execute` performs exactly
  // the calls the pre-task implementations made, in the same order;
  // `onSuccess` / `onFailure` apply the same user-visible strings.
  // Query results are tracked by the queries themselves (`current` /
  // status) and exposed through the returned getters.
  // ---------------------------------------------------------------------------

  // One query for both connection checks: "plain" re-reads the saved
  // file (overview check); "draft" checks the in-memory edits without
  // saving — Settings edits bind `config` directly, and the wizard
  // applies its server draft first. Both modes share the success strings.
  const checkQuery = createQuery({
    timeoutMs: 120_000,
    combinator: waitPrevious,
    execute: async (_signal: AbortSignal, mode: "plain" | "draft") => {
      if (mode === "draft" && config) return runCheck(config);
      return runCheck();
    },
    onSuccess: (result) => {
      if (result.every((check) => check.ok)) recordSuccess(m.store_connection_check_passed());
      else {
        recordSuccess("");
        recordLocalError(m.store_connection_checks_failed());
      }
    },
    onFailure: (failure) => recordFailure(failure),
  });

  // Adopt a freshly saved config: normalize, refresh the YAML text
  // from disk, reset the clean snapshot. Shared by every save path.
  async function adoptSavedConfig(
    saved: CollectorConfig | null | undefined,
    fallback: CollectorConfig | null,
  ): Promise<void> {
    config = normalizeConfig(saved ?? fallback ?? defaultConfig());
    yamlText = await fetchConfigText();
    yamlSavedText = yamlText;
    markClean();
  }

  const saveSettingsTask = createTask({
    timeoutMs: 120_000,
    execute: async (_signal: AbortSignal) => {
      const current = config;
      if (!current) return;
      const res = await saveConfig(current);
      await adoptSavedConfig(res.config, current);
    },
    onSuccess: () => {
      if (connectionConfigured(config)) needsConnectionSetup = false;
      recordSuccess(m.store_settings_saved());
    },
    onFailure: (failure) => recordFailure(failure),
  });

  const saveYamlTask = createTask({
    timeoutMs: 120_000,
    execute: async (_signal: AbortSignal) => {
      const res = await saveConfigText(yamlText);
      await adoptSavedConfig(res.config, config);
    },
    onSuccess: () => {
      if (connectionConfigured(config)) needsConnectionSetup = false;
      recordSuccess(m.store_yaml_saved());
    },
    onFailure: (failure) => recordFailure(failure),
  });

  const reloadTask = createTask({
    timeoutMs: 120_000,
    execute: async (_signal: AbortSignal) => {
      await reloadConfigAndYaml();
    },
    onSuccess: () => {
      recordSuccess(m.store_config_reloaded());
    },
    onFailure: (failure) => recordFailure(failure),
  });

  // One query for collecting now (real or as a preview).
  const runQuery = createQuery({
    timeoutMs: 3_600_000,
    combinator: waitPrevious,
    execute: async (signal: AbortSignal, mode: "run-once" | "dry-run") => {
      signal.addEventListener("abort", () => void cancelRun().catch(() => {}), { once: true });
      return runOnce(mode === "dry-run");
    },
    onSuccess: (result, mode) => {
      for (const outcome of result) {
        lastCollectionAt[outcome.source] = Date.now();
      }
      recordSuccess(
        mode === "dry-run" ? m.store_preview_complete() : m.store_collection_complete(),
      );
    },
    onFailure: (failure) => recordFailure(failure),
  });

  const startTask = createTask({
    timeoutMs: 30_000,
    execute: async (_signal: AbortSignal) => {
      await startDaemon(false);
    },
    onSuccess: () => {
      // Immediate refresh of the derived daemon status (the polling query
      // below would also pick it up within one tick).
      daemonStatusQuery.run();
      recordSuccess(m.store_collecting_started());
    },
    onFailure: (failure) => recordFailure(failure),
  });

  const stopTask = createTask({
    timeoutMs: 30_000,
    execute: async (_signal: AbortSignal) => {
      await stopDaemon();
    },
    onSuccess: () => {
      daemonStatusQuery.run();
      recordSuccess(m.store_collecting_paused());
    },
    onFailure: (failure) => recordFailure(failure),
  });

  // Autostart never set the busy label (the checkbox stays enabled while
  // the toggle runs); the optimistic assignment mirrors the layout's old
  // direct `app.autostart = checked` before the call, and failure reverts.
  const autostartTask = createTask({
    timeoutMs: 30_000,
    execute: async (_signal: AbortSignal, enabled: boolean) => {
      autostart = enabled;
      await setAutostart(enabled);
    },
    onSuccess: (_result, enabled) => {
      recordSuccess("");
      autostart = enabled;
    },
    onFailure: (failure, enabled) => {
      recordFailure(failure);
      autostart = !enabled;
    },
  });

  // Native picker dialogs are tasks too: failures surface through the
  // derived `error` getter and the busy label shows while the dialog is
  // open. The user may take minutes in the dialog, hence the generous
  // timeout. `target` is the source to assign the picked `path` on.
  const browseTask = createTask({
    timeoutMs: 600_000,
    execute: async (_signal: AbortSignal, directory: boolean, target: SourceConfig) => {
      const picked = directory ? await pickDirectory() : await pickFile();
      if (!picked) return;
      target.path = picked;
    },
    onFailure: (failure) => recordFailure(failure),
  });

  // Capture-file import: same loop the Capture page used to run locally
  // (per-file results pushed live), but rooted in the factory so it
  // survives route changes. On success, succeeded paths drop out of the
  // selection (failures stay for retry). No total timeout: an
  // explicit user import (a large Takeout history runs for hours)
  // is cancellable via doCancelCaptureFiles, and the backend checks
  // the cancel flag between entries — a wall-clock cap would only
  // kill healthy long imports (it did, at exactly 1h).
  const fileCaptureTask = createTask({
    timeoutMs: 0,
    execute: async (
      signal: AbortSignal,
      paths: string[],
      options: { dryRun: boolean; fetchSubtitles: boolean; fallbackMetadata: boolean },
      onProgress: (progress: FileCaptureProgress) => void,
    ) => {
      const { dryRun, fetchSubtitles, fallbackMetadata } = options;
      // Backend cooperative cancel rides the task signal: aborting
      // this task (Cancel button, timeout) flips the collector's
      // between-items cancel flag via cancel_run.
      signal.addEventListener("abort", () => void cancelRun().catch(() => {}), { once: true });
      for (const path of paths) {
        if (signal.aborted) {
          onProgress({ currentPath: null });
          return;
        }
        onProgress({ currentPath: path });
        try {
          const outcome = await capturePath(path, dryRun, fetchSubtitles, fallbackMetadata);
          onProgress({ currentPath: path, result: { path, ok: true, outcome } });
        } catch (err) {
          onProgress({
            currentPath: path,
            result: { path, ok: false, error: errorMessage(err) },
          });
        }
      }
    },
    onSuccess: (_result, paths, options) => {
      void clearPendingCapture().catch(() => {});
      fileCaptureCurrentPath = null;
      if (!options.dryRun) {
        const failed = fileCaptureResults.filter((r) => !r.ok).map((r) => r.path);
        // Drop succeeded paths from the selection; keep failures for
        // retry and anything queued mid-run for the next run.
        fileCapturePaths = fileCapturePaths.filter((p) => !paths.includes(p) || failed.includes(p));
      }
    },
    onFailure: (failure) => {
      fileCaptureCurrentPath = null;
      fileCaptureError = failureMessage(failure);
    },
  });

  // Capture-page pickers (file/folder): failures surface inline on the
  // Capture page via fileCaptureError, like the old page-local handlers.
  const captureBrowseTask = createTask({
    timeoutMs: 600_000,
    execute: async (_signal: AbortSignal, directory: boolean) => {
      const picked = directory ? await pickDirectory() : await pickFile();
      if (picked) addCapturePaths([picked]);
    },
    onFailure: (failure) => {
      fileCaptureError = failureMessage(failure);
    },
  });

  const keyringTask = createTask({
    timeoutMs: 30_000,
    execute: async (_signal: AbortSignal, key: string) => setServerApiKey(key),
    onFailure: (failure) => recordFailure(failure),
  });

  // Silent background update check: no busy label and no failure toast
  // (offline / no release yet is normal); a found update lands in
  // `availableUpdate` for the Settings banner.
  const checkUpdateTask = createTask({
    timeoutMs: 30_000,
    execute: async () => checkAppUpdate(),
    onSuccess: (update) => {
      availableUpdate = update;
    },
  });

  // The automatic (startup) check: a no-op when launched with
  // --disable-automatic-updates. Manual checks go through
  // checkForUpdateNow below and are not gated.
  function runAutomaticUpdateCheck(): void {
    if (automaticUpdatesDisabled) return;
    checkUpdateTask.run();
  }

  const downloadUpdateTask = createTask({
    timeoutMs: 600_000,
    execute: async () => downloadAppUpdate(),
    onSuccess: () => recordSuccess(m.store_update_installed()),
    onFailure: (failure) => recordFailure(failure),
  });

  // Save-only task: the follow-up (start polling / run once) is kicked
  // off from onSuccess, so a failure here always means the save itself
  // failed and the appended source rolls back unconditionally.
  const finishWizardTask = createTask({
    timeoutMs: 3_600_000,
    execute: async (_signal: AbortSignal, source: SourceConfig, _mode: "start" | "finish") => {
      const cfg = config;
      if (!cfg) return false;
      source.rules ??= [];
      source.pdf_passwords ??= {};
      for (const key of [
        "path",
        "url",
        "host",
        "username",
        "password_env",
        "mailbox",
        "channel_id",
        "api_key_env",
        "name",
      ] as const) {
        const value = source[key];
        if (typeof value === "string" && value.trim() === "") delete source[key];
      }
      cfg.sources ??= [];
      cfg.sources.push(source);
      const res = await saveConfig(cfg);
      await adoptSavedConfig(res.config, cfg);
      return true;
    },
    onSuccess: (_result, _source, mode) => {
      if (connectionConfigured(config)) needsConnectionSetup = false;
      if (config) expandSourceIndex = config.sources.length - 1;
      recordSuccess(m.store_source_saved());
      invalidateCheck();
      if (mode === "start") startTask.run();
    },
    onFailure: (_failure, source) => {
      recordFailure(_failure);
      const index = config?.sources?.indexOf(source) ?? -1;
      if (index >= 0) config?.sources?.splice(index, 1);
    },
  });

  // ---------------------------------------------------------------------------
  // Real queries (createQuery from mem2-ui), created inside the factory so
  // their deps `$effect`s root in the layout component that calls
  // the factory. Combinators default to `abortPrevious`.
  // ---------------------------------------------------------------------------

  const loadQuery = createQuery({
    deps: () => [] as [],
    timeoutMs: 120_000,
    execute: async () => {
      const [info, cfgRes, text, running, auto] = await Promise.all([
        fetchAppInfo(),
        fetchConfig(),
        fetchConfigText(),
        daemonStatus(),
        autostartEnabled(),
      ]);
      return { appInfo: info, config: cfgRes.config ?? {}, text, running, auto };
    },
    onSuccess: (result) => {
      loadFailed = false;
      platform = result.appInfo.platform;
      automaticUpdatesDisabled = result.appInfo.automaticUpdatesDisabled;
      configReadOnly = result.appInfo.configReadOnly;
      config = normalizeConfig(result.config);
      needsConnectionSetup = !result.appInfo.configExists || !connectionConfigured(config);
      seedServerDraft();
      yamlText = result.text;
      yamlSavedText = result.text;
      // Seed the derived daemon status with the initial-load value; the
      // polling query below keeps it current from here on.
      daemonStatusQuery.current = result.running;
      autostart = result.auto;
      markClean();
      if (!needsConnectionSetup) void resumePendingCapture();
      runAutomaticUpdateCheck();
    },
    onFailure: (failure) => {
      loadFailed = true;
      recordFailure(failure);
    },
  });

  function retryLoad(): void {
    loadFailed = false;
    loadQuery.run();
  }

  // Polling query backing the derived `daemonRunning` getter: seeded
  // by the initial load above, then refreshed on every interval tick
  // for the layout's lifetime (deliberately never cleaned up).
  const daemonStatusQuery = createQuery({
    initialValue: false,
    timeoutMs: 30_000,
    execute: async () => daemonStatus(),
  });
  // Log subscription as a task: execute subscribes and resolves with
  // the unsubscribe handle, captured in onSuccess for the layout
  // effect's cleanup. Failures are deliberately unreported —
  // streaming is best-effort and one-shot actions still surface their
  // own errors — hence it is also absent from busyTasks (no busy
  // label, no derived error).
  let cancelSubscription: (() => void) | undefined;
  const logSubscriptionTask = createTask({
    execute: async (_signal: AbortSignal) =>
      subscribeLogs((message) => {
        if (message.kind === "log") {
          appendLog(message.line);
        } else if (message.kind === "poll-started") {
          appendLog(`poll-started: ${message.source}`);
        } else {
          appendLog(`poll-finished: ${message.source}: ${statsSummary(message.stats)}`);
          // A daemon poll finished: its outcome supersedes any earlier
          // manual run for that source (the stats were just upserted),
          // so drop the manual-run result instead of shadowing polls.
          runQuery.clear();
          upsertPollOutcome({ source: message.source, stats: message.stats });
          lastCollectionAt[message.source] = Date.now();
        }
      }),
    onSuccess: (unsubscribe) => {
      cancelSubscription = unsubscribe;
    },
  });

  $effect(() => {
    logSubscriptionTask.run();
    const timer = setInterval(() => {
      void daemonStatusQuery.run();
    }, 3000);

    return () => {
      cancelSubscription?.();
      cancelSubscription = undefined;
      clearInterval(timer);
    };
  });

  // ---------------------------------------------------------------------------
  // Busy derivation: the label of the first processing action in
  // priority order (see busyEntries below). Background queries (initial
  // load, daemon polling) are deliberately absent — they never count
  // as busy. `autostartTask` is scanned too but has no label (its
  // checkbox stays enabled while toggling). `finishWizardTask` is
  // included so the wizard's save/start spinner keeps working.
  // ---------------------------------------------------------------------------

  // Each entry pairs a task with its label (or a label function of its
  // typed run args via `matches()` narrowing) at registration — no
  // identity maps or state casts. Order is priority order.
  const busyEntries: {
    task: { readonly isProcessing: boolean };
    label: () => string | null;
  }[] = [
    { task: keyringTask, label: () => m.store_busy_storing_api_key() },
    { task: downloadUpdateTask, label: () => m.store_busy_downloading_update() },
    { task: checkQuery, label: () => m.store_busy_checking_connection() },
    {
      task: runQuery,
      label: () =>
        runQuery.matches("processing") && runQuery.state.args[0] === "dry-run"
          ? m.store_busy_previewing()
          : m.store_busy_collecting_now(),
    },
    { task: saveSettingsTask, label: () => m.store_busy_saving_settings() },
    { task: saveYamlTask, label: () => m.store_busy_saving_yaml() },
    { task: reloadTask, label: () => m.store_busy_reloading_config() },
    { task: startTask, label: () => m.store_busy_turning_on_collecting() },
    { task: stopTask, label: () => m.store_busy_pausing_collecting() },
    { task: autostartTask, label: () => null },
    {
      task: finishWizardTask,
      label: () =>
        finishWizardTask.matches("processing") && finishWizardTask.state.args[1] === "start"
          ? m.store_busy_turning_on_collecting()
          : m.store_busy_saving_source(),
    },
    { task: fileCaptureTask, label: () => m.store_busy_importing_files() },
    { task: browseTask, label: () => m.store_busy_browsing() },
    { task: captureBrowseTask, label: () => m.store_busy_browsing() },
  ];

  const lastCheckOk = $derived(
    checkQuery.isFailed
      ? false
      : checkQuery.current
        ? checkQuery.current.every((check) => check.ok)
        : null,
  );
  const dirty = $derived(config !== null && JSON.stringify(config) !== snapshot);
  const yamlDirty = $derived(yamlText !== yamlSavedText);
  const busy = $derived(activeBusyLabel());
  const showConnectionDialog = $derived(config !== null && needsConnectionSetup);
  // Client (search/document/capture) queries gate on this in their `deps`
  // so nothing fires before config load or behind the first-run modal.
  const connectionReady = $derived(config !== null && !needsConnectionSetup);

  function activeBusyLabel(): string | null {
    for (const entry of busyEntries) {
      if (!entry.task.isProcessing) continue;
      const label = entry.label();
      if (label) return label;
    }
    return null;
  }

  // ---------------------------------------------------------------------------
  // Action wrappers exposed as methods on the returned store object.
  // ---------------------------------------------------------------------------

  function doCheck(): void {
    checkQuery.run("plain");
  }

  // Settings edits bind cfg.server directly, so the draft check sends
  // the current edits to the backend without persisting them — unlike
  // wizardTestConnection, there is no server draft to apply first.
  function checkConnectionDraft(): void {
    checkQuery.run("draft");
  }

  function doRunOnce(dry: boolean): void {
    runQuery.run(dry ? "dry-run" : "run-once");
  }

  // Same signal-driven cooperative cancel as capture import.
  function doCancelRun(): void {
    runQuery.abort();
  }

  function addCapturePaths(paths: string[]): void {
    for (const path of paths) {
      if (path && !fileCapturePaths.includes(path)) fileCapturePaths.push(path);
    }
  }

  function removeCapturePath(path: string): void {
    const index = fileCapturePaths.indexOf(path);
    if (index >= 0) fileCapturePaths.splice(index, 1);
  }

  // Resume an import interrupted by a quit/upgrade: the pending
  // record (paths + options, written at import start) is restored
  // and re-run; checkpointed collector entries skip via state.
  // Explicit cancel and successful completion clear the record, so
  // this only fires for genuinely interrupted runs. Once per launch.
  async function resumePendingCapture(): Promise<void> {
    if (pendingResumed) return;
    pendingResumed = true;
    try {
      const pending = await readPendingCapture();
      if (!pending || pending.paths.length === 0) return;
      fileCapturePaths = [...pending.paths];
      fileCaptureOptions.dryRun = pending.dryRun;
      fileCaptureOptions.fetchSubtitles = pending.fetchSubtitles;
      fileCaptureOptions.fallbackMetadata = pending.fallbackMetadata;
      doCaptureFiles();
    } catch {
      // Best-effort resume: a missing/corrupt record or a failed
      // restart leaves the Capture page exactly as it was.
    }
  }

  function doCaptureFiles(): void {
    if (fileCapturePaths.length === 0 || fileCaptureTask.isProcessing || !connectionReady) return;
    fileCaptureError = "";
    // Snapshot the options so later toggle flips don't affect the
    // in-flight run; progress lands in store state via the callback.
    fileCaptureResults = [];
    // Persist the in-flight import so a quit/upgrade mid-run resumes
    // on next launch (see resumePendingCapture).
    void writePendingCapture({
      paths: [...fileCapturePaths],
      dryRun: fileCaptureOptions.dryRun,
      fetchSubtitles: fileCaptureOptions.fetchSubtitles,
      fallbackMetadata: fileCaptureOptions.fallbackMetadata,
    }).catch(() => {});
    fileCaptureTask.run([...fileCapturePaths], { ...fileCaptureOptions }, (progress) => {
      fileCaptureCurrentPath = progress.currentPath;
      if (progress.result) fileCaptureResults.push(progress.result);
    });
  }

  // Backend cancellation rides the task AbortSignal (wired in each
  // execute above), so aborting locally is the only trigger needed.
  function doCancelCaptureFiles(): void {
    // Explicit cancel: drop the pending record so the import does
    // not resume on next launch.
    void clearPendingCapture().catch(() => {});
    fileCaptureTask.abort();
  }

  function browseCaptureFile(): void {
    fileCaptureError = "";
    captureBrowseTask.run(false);
  }

  function browseCaptureFolder(): void {
    fileCaptureError = "";
    captureBrowseTask.run(true);
  }

  function doStart(): void {
    startTask.run();
  }

  function downloadAvailableUpdate(): void {
    downloadUpdateTask.run();
  }

  // Manual update check (the Settings button shown when automatic
  // startup checks are disabled via --disable-automatic-updates).
  function checkForUpdateNow(): void {
    checkUpdateTask.run();
  }

  function doStop(): void {
    stopTask.run();
  }

  function doSaveSettings(): void {
    if (configReadOnly) return;
    saveSettingsTask.run();
  }

  function doSaveYaml(callbacks?: { onDone?: (saved: boolean) => void }): void {
    if (configReadOnly) {
      callbacks?.onDone?.(false);
      return;
    }
    saveYamlTask.runAsync().then(
      () => callbacks?.onDone?.(true),
      () => callbacks?.onDone?.(false),
    );
  }

  function doReload(): void {
    reloadTask.run();
  }

  function browseSource(src: SourceConfig): void {
    browseTask.run(sourcePathIsDirectory(src), src);
  }

  // Reveal a collected document's local file; failures surface as a toast
  // (the file may have moved, or the doc came from another machine).
  // Synchronous per the action convention above: fire-and-forget, errors
  // are recorded locally instead of propagated to the caller.
  function openCollectedFile(externalId: string): void {
    openCollectedFileCmd(externalId).catch((e: unknown) => {
      recordLocalError(errorMessage(e));
    });
  }

  function toggleAutostart(enabled: boolean): void {
    autostartTask.run(enabled);
  }

  function openSettings(): void {
    settingsOpen = true;
  }

  function closeSettings(): void {
    settingsOpen = false;
  }

  function queueCaptureDrop(paths: string[]): void {
    captureDrop = { paths, at: Date.now() };
  }

  function clearCaptureDrop(): void {
    captureDrop = null;
  }

  function dismissSettlement(): void {
    if (settlement) dismissedSeq = settlement.at;
  }

  // Restore the in-memory config from the last clean snapshot (load or
  // successful save), discarding unsaved form edits.
  function discardChanges(): void {
    if (!snapshot) return;
    try {
      config = normalizeConfig(JSON.parse(snapshot) as CollectorConfig);
    } catch {
      return;
    }
    dismissSettlement();
    invalidateCheck();
  }

  function clearLogs(): void {
    logLines = [];
  }

  function completeConnectionSetup(callbacks?: { onDone?: (saved: boolean) => void }): void {
    if (!config || !serverDraft.url.trim()) {
      callbacks?.onDone?.(false);
      return;
    }
    applyServerDraft();
    void persistDraftApiKey().then(async (persisted) => {
      if (!persisted) {
        callbacks?.onDone?.(false);
        return;
      }
      try {
        await saveSettingsTask.runAsync();
        callbacks?.onDone?.(true);
      } catch {
        callbacks?.onDone?.(false);
      }
    });
  }

  function invalidateCheck(): void {
    checkQuery.clear();
    checkQuery.current = undefined;
  }

  // Store a typed wizard key in the OS keyring and clear the draft field;
  // blank keeps whatever the config/env already resolves to.
  async function persistDraftApiKey(): Promise<boolean> {
    const key = serverDraft.api_key.trim();
    if (!key) return true;
    try {
      await keyringTask.runAsync(key);
      serverDraft.api_key = "";
      return true;
    } catch {
      return false;
    }
  }

  // Settings counterpart: store a typed key, then clear token_env in the
  // in-memory config so the following save persists the switch to keyring
  // resolution. Reports false via the callback when the keyring write
  // failed (already recorded by the task); the caller should not save then.
  function setServerApiKeyValue(key: string, onDone: (stored: boolean) => void): void {
    keyringTask.runAsync(key).then(
      () => {
        if (config) {
          config.server ??= {};
          config.server.token_env = null;
        }
        onDone(true);
      },
      () => onDone(false),
    );
  }

  function wizardTestConnection(): void {
    applyServerDraft();
    void persistDraftApiKey().then((persisted) => {
      if (persisted) checkQuery.run("draft");
    });
  }

  function finishWizard(
    source: SourceConfig,
    mode: "start" | "finish",
    callbacks?: { onDone?: (saved: boolean) => void },
  ): void {
    if (!config || !source) {
      callbacks?.onDone?.(false);
      return;
    }
    finishWizardTask.runAsync(source, mode).then(
      (saved) => callbacks?.onDone?.(saved),
      () => callbacks?.onDone?.(false),
    );
  }

  return {
    // Field getters (setters only where a page binds/assigns the field
    // directly: the YAML text and clearing the wizard's expand request).
    get config() {
      return config;
    },
    get yamlText() {
      return yamlText;
    },
    set yamlText(text: string) {
      yamlText = text;
    },
    get yamlDirty() {
      return yamlDirty;
    },
    get busy() {
      return busy;
    },
    get error() {
      return error;
    },
    get notice() {
      return notice;
    },
    get checkResults() {
      return checkQuery.current ?? [];
    },
    get wizardChecked() {
      return lastCheckOk;
    },
    get outcomes() {
      return runQuery.current ?? pollOutcomes;
    },
    get lastCollectionAt() {
      return lastCollectionAt;
    },
    get logLines() {
      return logLines;
    },
    get daemonRunning() {
      return daemonStatusQuery.current ?? false;
    },
    get autostart() {
      return autostart;
    },
    get platform() {
      return platform;
    },
    get serverDraft() {
      return serverDraft;
    },
    get expandSourceIndex() {
      return expandSourceIndex;
    },
    set expandSourceIndex(index: number | null) {
      expandSourceIndex = index;
    },
    get dirty() {
      return dirty;
    },
    get availableUpdate() {
      return availableUpdate;
    },
    get automaticUpdatesDisabled() {
      return automaticUpdatesDisabled;
    },
    get configReadOnly() {
      return configReadOnly;
    },
    get loadFailed() {
      return loadFailed;
    },
    // First run (no config file yet, or no server URL in it): the layout
    // shows a blocking connection-setup modal until the user continues
    // with a server URL saved. It cannot be dismissed/skipped.
    get showConnectionDialog() {
      return showConnectionDialog;
    },
    get connectionReady() {
      return connectionReady;
    },
    get settingsOpen() {
      return settingsOpen;
    },
    get captureDrop() {
      return captureDrop;
    },
    get fileCapturePaths() {
      return fileCapturePaths;
    },
    get fileCaptureResults() {
      return fileCaptureResults;
    },
    get fileCaptureOptions() {
      return fileCaptureOptions;
    },
    get fileBusy() {
      return fileCaptureTask.isProcessing;
    },
    get runProcessing() {
      return runQuery.isProcessing;
    },
    get fileCaptureError() {
      return fileCaptureError;
    },
    get fileCaptureCurrentPath() {
      return fileCaptureCurrentPath;
    },
    doCheck,
    checkConnectionDraft,
    setServerApiKeyValue,
    doSaveSettings,
    doSaveYaml,
    doReload,
    doRunOnce,
    doCancelRun,
    doStart,
    downloadAvailableUpdate,
    checkForUpdateNow,
    doStop,
    toggleAutostart,
    browseSource,
    openCollectedFile,
    wizardTestConnection,
    openSettings,
    closeSettings,
    queueCaptureDrop,
    clearCaptureDrop,
    addCapturePaths,
    removeCapturePath,
    doCaptureFiles,
    doCancelCaptureFiles,
    browseCaptureFile,
    browseCaptureFolder,
    dismissSettlement,
    discardChanges,
    retryLoad,
    clearLogs,
    completeConnectionSetup,
    invalidateCheck,
    finishWizard,
  };
}

export type AppStore = ReturnType<typeof createAppStore>;

// Typed context for the store instance the root layout creates: the layout
// calls `setApp` with a fresh store and route pages read it with `getApp()`.
export const [getApp, setApp] = createContext<AppStore>();
