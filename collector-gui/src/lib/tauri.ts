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

export interface AppInfo {
  configPath: string;
  configExists: boolean;
  platform: string;
  daemonRunning: boolean;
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

export interface ToolsConfig {
  ocr_below_chars?: number | null;
  ocr_mode?: string | null;
  stt: SttConfig;
  commands: Record<string, string>;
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
export async function capturePath(path: string, dryRun: boolean): Promise<SourceOutcome> {
  return invoke<SourceOutcome>("capture_path", { path, dryRun });
}

export interface SourcePreview {
  name: string;
  items: number;
  latestMtimeSecs: number;
  samples: string[];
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
  const { open } = await import("@tauri-apps/plugin-dialog");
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
  const { isEnabled } = await import("@tauri-apps/plugin-autostart");
  return isEnabled();
}

export async function setAutostart(enabled: boolean): Promise<void> {
  const { enable, disable } = await import("@tauri-apps/plugin-autostart");
  if (enabled) await enable();
  else await disable();
}

// ---------------------------------------------------------------------------
// Client API (search / documents / capture). Every call is proxied by the
// Rust side, which resolves the bearer token from the collector config;
// the token value itself never reaches JavaScript. Shapes mirror the
// server DTOs (`web/src/lib/types.ts`); the server serialises every
// field, so `Option`s arrive as `null`, never omitted.
// ---------------------------------------------------------------------------

export type CategoryKind = "topic" | "durability" | "language";

export interface Category {
  kind: CategoryKind;
  label: string;
}

export interface CategoryCount {
  kind: CategoryKind;
  label: string;
  count: number;
}

export interface CategoriesResponse {
  categories: CategoryCount[];
}

export type SourceType = "note" | "web" | "video" | "document" | "other";

export const SOURCE_TYPES: { value: SourceType; label: string }[] = [
  { value: "note", label: "Note" },
  { value: "web", label: "Web" },
  { value: "video", label: "Video" },
  { value: "document", label: "Document" },
  { value: "other", label: "Other" },
];

export interface DocumentSummary {
  id: string;
  seq: number;
  title: string | null;
  url: string | null;
  external_id: string | null;
  domain: string | null;
  source_type: string;
  summary: string | null;
  categories: Category[];
  word_count: number;
  chunk_count: number;
  embedded: boolean;
  embedded_count: number;
  storage_tier: string;
  captured_at: string;
  updated_at: string;
}

export interface DocumentBody extends DocumentSummary {
  body: string | null;
}

export interface Hit {
  document_id: string;
  seq: number;
  title: string | null;
  url: string | null;
  domain: string | null;
  source_type: string;
  summary: string | null;
  categories: Category[];
  snippet: string;
  score: number;
  matched: "text" | "semantic" | "both";
  distance: number | null;
  chunk_ordinal: number | null;
  captured_at: string;
}

export interface SearchResponse {
  results: Hit[];
  total: number;
  limit: number;
  offset: number;
  mode: string;
  query: string;
  counts: { both: number; text: number; semantic: number };
  degraded: boolean;
  notes: string[];
  took_ms: number;
}

export interface ListDocumentsResponse {
  documents: DocumentSummary[];
  limit: number;
  offset: number;
}

export interface RelatedResponse {
  document_id: string;
  limit: number;
  related: Hit[];
}

export interface DeletedResponse {
  deleted: number;
}

export interface CaptureQuality {
  chars?: number | null;
  link_density?: number | null;
  paragraphs?: number | null;
  root?: string | null;
}

export interface CaptureInput {
  body: string;
  title?: string | null;
  url?: string | null;
  external_id?: string | null;
  idempotency_key?: string | null;
  source_type?: string | null;
  processing?: "prose" | "verbatim" | null;
  quality?: CaptureQuality | null;
}

export interface CaptureResult {
  id: string;
  seq: number;
  status: string;
  duplicate: boolean;
  matched_by: string;
  embedded: boolean;
  chunk_count: number;
  word_count: number;
}

/** The filter vocabulary shared by `/search` and `/documents`. */
export interface DocumentFilters {
  source_type?: string;
  domain?: string;
  since?: string;
  until?: string;
  external_id?: string;
  url?: string;
  /** Required `kind:label` categories (repeatable). */
  category?: string[];
}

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

export async function clientCreateDocument(
  body: CaptureInput,
  idempotencyKey?: string,
): Promise<CaptureResult> {
  return invoke<CaptureResult>("client_create_document", {
    body,
    idempotencyKey: idempotencyKey ?? null,
  });
}
