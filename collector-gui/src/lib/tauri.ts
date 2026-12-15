// Typed wrapper over the Tauri command surface defined in
// `src-tauri/src/lib.rs`, with an in-memory browser mock so the same page
// works under `pnpm run dev:browser` (plain Vite, no webview) for UI-only
// iteration.
//
// Secret hygiene mirrors the Rust side: the form config is the *redacted*
// view (literal tokens/passwords never round-trip to JS; blank
// pdf_passwords values mean "keep what's in the file"), so nothing here
// ever resolves an env var into a value it hands to the page.
//
// Two implementations of this surface exist: this file (real invoke
// calls) and tauri-mock.ts (browser dev). vite.config.ts aliases this
// module to the mock when VITE_BROWSER_MOCK=1; TypeScript always
// resolves types through this file.

import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWebview, type DragDropEvent } from "@tauri-apps/api/webview";
import { getCurrentWindow, type Theme } from "@tauri-apps/api/window";
import {
  disable as disableAutostart,
  enable as enableAutostart,
  isEnabled as autostartIsEnabled,
} from "@tauri-apps/plugin-autostart";
import { open } from "@tauri-apps/plugin-dialog";
import { check as checkForUpdate } from "@tauri-apps/plugin-updater";

import type {
  BulkRequest,
  BulkResponse,
  CaptureInput,
  CaptureQuality,
  CaptureResult,
  Category as GenCategory,
  CategoryCount as GenCategoryCount,
  DeletedResponse,
  DiscoverRequest,
  DiscoverResponse,
  DiscoverResult,
  Doc,
  DocBody,
  FilterQuery,
  Hit,
  ListDocumentsResponse,
  RelatedResponse,
  SearchResponse,
} from "#lib/api-types/types.gen";

// HTTP API types are generated from server/openapi.json (see
// openapi-ts.config.ts / `pnpm generate:api`) — never hand-edit types.gen.ts.
export type {
  BulkRequest,
  BulkResponse,
  CaptureInput,
  CaptureQuality,
  CaptureResult,
  DeletedResponse,
  DiscoverRequest,
  DiscoverResponse,
  DiscoverResult,
  Doc,
  Hit,
  ListDocumentsResponse,
  RelatedResponse,
  SearchResponse,
};

/// Operating system the app runs on, normalized by the backend from
/// `std::env::consts::OS`; "other" covers unsupported OSes (and the
/// browser mock used for frontend-only dev).
export type Platform = "windows" | "linux" | "macos" | "other";

export interface AppInfo {
  configPath: string;
  configExists: boolean;
  platform: Platform;
  daemonRunning: boolean;
  /** Launched with `--disable-automatic-updates`: no automatic startup update
   *  check (a manual check from Settings still works). */
  automaticUpdatesDisabled: boolean;
  /** Launched with `--read-only-config`: config editors are disabled
   *  and the backend refuses config saves. */
  configReadOnly: boolean;
}

export interface CheckResult {
  label: string;
  ok: boolean;
  message: string;
}

export interface Stats {
  created: number;
  updated: number;
  duplicate: number;
  skipped: number;
  failed: number;
}

export interface SourceOutcome {
  source: string;
  stats: Stats;
}

export type StreamMessage =
  | { kind: "log"; line: string }
  | { kind: "poll-started"; source: string }
  | { kind: "poll-finished"; source: string; stats: Stats };

// The collector config shape, mirroring the Rust `Config` JSON
// (`collector/src/config.rs`): required containers are always present
// in the serialized view; `Option` fields arrive as `null`.
export interface RuleConfig {
  path_glob?: string | null;
  filename_glob?: string | null;
  ext: string[];
  from_contains?: string | null;
  subject_contains?: string | null;
  content_contains?: string | null;
  content_regex?: string | null;
  skip?: boolean;
  title_template?: string | null;
  body_prefix?: string | null;
  body_suffix?: string | null;
  source_type?: string | null;
}

export type SourceKind = "folder" | "maildir" | "rss" | "imap" | "youtube_takeout" | "youtube_api";

export type TranscriptErrorPolicy = "fail" | "fallback";

export interface SourceConfig {
  name?: string | null;
  type: SourceKind;
  path?: string | null;
  url?: string | null;
  host?: string | null;
  port?: number | null;
  tls?: boolean | null;
  username?: string | null;
  password?: string | null;
  password_env?: string | null;
  mailbox?: string | null;
  recursive?: boolean | null;
  interval_secs?: number | null;
  max_per_poll?: number | null;
  fetch_article?: boolean | null;
  transcribe?: boolean | null;
  fetch_transcripts?: boolean | null;
  on_transcript_error?: TranscriptErrorPolicy | null;
  channel_id?: string | null;
  api_key_env?: string | null;
  rules: RuleConfig[];
  pre_extract?: string | null;
  post_capture?: string | null;
  id_prefix?: string | null;
  pdf_passwords: Record<string, string>;
  // Redaction flags set by the Rust side in the form view (see header).
  __passwordLiteralSet?: boolean;
}

export interface ServerConfig {
  url?: string | null;
  token?: string | null;
  token_env?: string | null;
  __tokenLiteralSet?: boolean;
  __keyringTokenSet?: boolean;
}

export interface SttConfig {
  url?: string | null;
  model?: string | null;
  api_key_env?: string | null;
  language?: string | null;
  chunk_mb?: number | null;
  chunk_secs?: number | null;
}

export interface CommandsConfig {
  extract_pdf_text?: string | null;
  ocr_image?: string | null;
  ocr_pdf?: string | null;
  render_pdf_pages?: string | null;
  transcribe?: string | null;
  fetch_subtitles?: string | null;
  download_audio?: string | null;
  extract_audio?: string | null;
  extract_subtitles?: string | null;
  segment_audio?: string | null;
  prepare_pdf?: string | null;
  pre_extract?: string | null;
  post_capture?: string | null;
}

export interface ToolsConfig {
  ocr_below_chars?: number | null;
  ocr_mode?: string | null;
  subtitle_languages?: string[] | null;
  stt: SttConfig;
  commands: CommandsConfig;
}

export function defaultConfig(): CollectorConfig {
  return { server: {}, tools: { stt: {}, commands: {} }, sources: [] };
}

export function defaultSource(): SourceConfig {
  return { type: "folder", name: "", rules: [], pdf_passwords: {} };
}

export interface CollectorConfig {
  server: ServerConfig;
  interval_secs?: number | null;
  state_file?: string | null;
  tools: ToolsConfig;
  sources: SourceConfig[];
}

export async function appInfo(): Promise<AppInfo> {
  return invoke<AppInfo>("app_info");
}

export async function getConfig(): Promise<{ config: CollectorConfig }> {
  return invoke<{ config: CollectorConfig }>("get_config");
}

export async function saveConfig(config: CollectorConfig): Promise<{ config: CollectorConfig }> {
  return invoke<{ config: CollectorConfig }>("save_config", { config });
}

export async function getConfigText(): Promise<string> {
  return invoke<string>("get_config_text");
}

export async function saveConfigText(text: string): Promise<{ config: CollectorConfig }> {
  return invoke<{ config: CollectorConfig }>("save_config_text", { text });
}

export async function runCheck(config?: CollectorConfig | null): Promise<CheckResult[]> {
  return invoke<CheckResult[]>("run_check", { config: config ?? null });
}

export interface AvailableUpdate {
  version: string;
  body?: string | null;
}

export async function checkAppUpdate(): Promise<AvailableUpdate | null> {
  const update = await checkForUpdate();
  return update ? { version: update.version, body: update.body ?? null } : null;
}

export async function downloadAppUpdate(): Promise<void> {
  const update = await checkForUpdate();
  if (update) await update.downloadAndInstall();
  await invoke("restart_app");
}

export async function setServerApiKey(key: string): Promise<void> {
  return invoke("set_server_api_key", { key });
}

export async function runOnce(dryRun: boolean): Promise<SourceOutcome[]> {
  return invoke<SourceOutcome[]>("run_once", { dryRun });
}

/**
 * Capture a dropped/picked file or folder (Capture page): Takeout
 * watch-history files/folders are parsed as such, everything else goes
 * through the catch-all folder import.
 */
export async function capturePath(
  path: string,
  dryRun: boolean,
  fetchSubtitles: boolean,
  fallbackMetadata: boolean,
): Promise<SourceOutcome> {
  return invoke<SourceOutcome>("capture_path", {
    path,
    dryRun,
    fetchSubtitles,
    fallbackMetadata,
  });
}

/**
 * An in-flight Capture-page import, persisted by the Rust side next
 * to the collector config. The store writes it when an import
 * starts, clears it on success or explicit cancel, and resumes it
 * on launch after a quit/upgrade mid-import (collector state
 * checkpoints make the resume skip already-recorded entries).
 */
export interface PendingCapture {
  paths: string[];
  dryRun: boolean;
  fetchSubtitles: boolean;
  fallbackMetadata: boolean;
}

export async function writePendingCapture(pending: PendingCapture): Promise<void> {
  return invoke("write_pending_capture", { ...pending });
}

export async function readPendingCapture(): Promise<PendingCapture | null> {
  return invoke<PendingCapture | null>("read_pending_capture");
}

export async function clearPendingCapture(): Promise<void> {
  return invoke("clear_pending_capture");
}

export interface SourcePreview {
  name: string;
  items: number;
  latestMtimeSecs: number;
  samples: string[];
  /** The source's local path as written in the saved config, if any. */
  path?: string | null;
  /** Local path problem for this source (e.g. its folder was moved), if any. */
  error?: string | null;
}

/** Per-source item counts/latest samples from the collector state file. */
export async function sourcePreviews(): Promise<SourcePreview[]> {
  return invoke<SourcePreview[]>("source_previews");
}

/** The collector config JSON Schema as parsed JSON (for the reference panel). */
export async function configSchema(): Promise<unknown> {
  const text = await invoke<string>("config_schema");
  return JSON.parse(text) as unknown;
}

export async function startDaemon(dryRun: boolean): Promise<void> {
  await invoke<void>("start_daemon", { dryRun });
}

export async function stopDaemon(): Promise<void> {
  await invoke<void>("stop_daemon");
}

/** Ask the running one-shot import/run to stop after the item in flight. */
export async function cancelRun(): Promise<void> {
  await invoke<void>("cancel_run");
}

export async function daemonStatus(): Promise<boolean> {
  return invoke<boolean>("daemon_status");
}

/// Register a native drag-drop handler; returns a synchronous cleanup
/// safe as an `$effect` teardown. Registration itself is async in
/// Tauri, so the cleanup cancels a pending registration too. In
/// browser-mock dev there is no webview: registration is a no-op.
export function onPathDrop(handler: (event: { payload: DragDropEvent }) => void): () => void {
  let cancelled = false;
  let unlisten: (() => void) | undefined;
  try {
    getCurrentWebview()
      .onDragDropEvent(handler)
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {
        // Drag-and-drop is unavailable in this environment.
      });
  } catch {
    // Drag-and-drop is unavailable in this environment.
  }
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

/// Sync the native window chrome (title bar) with the in-app theme.
/// `null` lets the OS decide (the "system" preference); an explicit
/// "light"/"dark" pins the chrome to match the webview. Failure (browser
/// dev, permission denied) leaves the webview theme standing on its own.
export async function setWindowTheme(theme: Theme | null): Promise<void> {
  try {
    await getCurrentWindow().setTheme(theme);
  } catch {
    // No native window to sync in this environment.
  }
}

export async function subscribeLogs(cb: (message: StreamMessage) => void): Promise<() => void> {
  const channel = new Channel<string>();
  channel.onmessage = (raw: string) => {
    let message: StreamMessage;
    try {
      message = JSON.parse(raw) as StreamMessage;
    } catch {
      message = { kind: "log", line: raw };
    }
    cb(message);
  };
  await invoke<void>("subscribe_logs", { onMessage: channel });
  // The Rust side stops forwarding when the channel closes; there is no
  // unsubscribe command, so the handle is a no-op.
  return () => {};
}

async function pickPath(directory: boolean): Promise<string | null> {
  const result: unknown = await open({ directory, multiple: false });
  if (Array.isArray(result)) return typeof result[0] === "string" ? result[0] : null;
  return typeof result === "string" ? result : null;
}

export async function pickDirectory(): Promise<string | null> {
  return pickPath(true);
}

export async function pickFile(): Promise<string | null> {
  return pickPath(false);
}

export async function autostartEnabled(): Promise<boolean> {
  return autostartIsEnabled();
}

export async function setAutostart(enabled: boolean): Promise<void> {
  if (enabled) await enableAutostart();
  else await disableAutostart();
}

// ---------------------------------------------------------------------------
// Client API (search / documents / capture). Every call is proxied by the
// Rust side, which resolves the bearer token from the collector config;
// the token value itself never reaches JavaScript. Shapes mirror the
// server DTOs (`web/src/lib/types.ts`); the server serialises every
// field, so `Option`s arrive as `null`, never omitted.
// ---------------------------------------------------------------------------

export type CategoryKind = "topic" | "durability" | "language";

// Generated Category/CategoryCount carry `kind: string`; narrow it to
// the closed CategoryKind union at this boundary (the server only ever
// assigns these three kinds — see collector categorize KINDS).
export type Category = Omit<GenCategory, "kind"> & { kind: CategoryKind };
export type CategoryCount = Omit<GenCategoryCount, "kind"> & { kind: CategoryKind };
export type CategoriesResponse = { categories: CategoryCount[] };

export type SourceType = "note" | "web" | "video" | "document" | "other";

export const SOURCE_TYPES: { value: SourceType; label: string }[] = [
  { value: "note", label: "Note" },
  { value: "web", label: "Web" },
  { value: "video", label: "Video" },
  { value: "document", label: "Document" },
  { value: "other", label: "Other" },
];

// Document shapes derive from the generated Doc/DocBody (same pattern
// as web's types.ts): required fields (undefined stripped, nulls kept),
// categories always present.
type RequiredFields<T> = { [K in keyof T]-?: Exclude<T[K], undefined> };
export type DocumentSummary = Omit<RequiredFields<Doc>, "categories"> & { categories: Category[] };
export type DocumentBody = Omit<RequiredFields<DocBody>, "categories"> & { categories: Category[] };

/** The filter vocabulary shared by `/search` and `/documents`, derived
 * from the generated FilterQuery with nulls stripped (the GUI only
 * sends present values). */
export type DocumentFilters = { [K in keyof FilterQuery]?: Exclude<FilterQuery[K], null> };

export interface SearchBody extends DocumentFilters {
  q: string;
  mode: "hybrid" | "text" | "semantic";
  limit: number;
  offset: number;
}

export interface ListDocumentsQuery extends DocumentFilters {
  limit: number;
  offset: number;
}

export async function clientSearch(body: SearchBody): Promise<SearchResponse> {
  return invoke<SearchResponse>("client_search", { body });
}

/**
 * One web-search call (`POST /api/v1/discover`), mapped to the shared
 * panel's camelCase shape. Like the other `client_*` wrappers it takes
 * no AbortSignal — the Tauri invoke cannot be aborted; the panel's
 * query discards stale answers instead.
 */
export async function clientDiscover(
  body: DiscoverRequest,
): Promise<{ results: DiscoverResult[]; tookMs: number }> {
  const wire = await invoke<DiscoverResponse>("client_discover", { body });
  return { results: wire.results, tookMs: wire.took_ms };
}

export async function clientListDocuments(
  query: ListDocumentsQuery,
): Promise<ListDocumentsResponse> {
  return invoke<ListDocumentsResponse>("client_list_documents", { query });
}

export async function clientListCategories(): Promise<CategoriesResponse> {
  return invoke<CategoriesResponse>("client_list_categories");
}

export async function clientGetDocument(id: string): Promise<DocumentBody> {
  return invoke<DocumentBody>("client_get_document", { id });
}

export async function clientGetRelated(id: string, limit?: number): Promise<RelatedResponse> {
  return invoke<RelatedResponse>("client_get_related", { id, limit: limit ?? null });
}

export async function clientDeleteDocument(id: string): Promise<DeletedResponse> {
  return invoke<DeletedResponse>("client_delete_document", { id });
}

export async function clientBulkDocuments(body: BulkRequest): Promise<BulkResponse> {
  return invoke<BulkResponse>("client_bulk_documents", { body });
}

export async function clientCreateDocument(
  body: CaptureInput,
  idempotencyKey?: string,
): Promise<CaptureResult> {
  return invoke<CaptureResult>("client_create_document", {
    body,
    idempotencyKey: idempotencyKey ?? null,
  });
}

/** Reveal the local file a collected document came from. */
export async function openCollectedFile(externalId: string): Promise<void> {
  return invoke<void>("open_collected_file", { externalId });
}
