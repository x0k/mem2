// Browser-dev mock backend: in-memory config/logs so the same page
// works under plain `pnpm dev:browser` (no webview) for UI iteration.
// vite.config.ts aliases `./tauri` imports to this file when
// VITE_BROWSER_MOCK=1; production builds exclude it entirely.

import type { DragDropEvent } from "@tauri-apps/api/webview";

import type {
  AppInfo,
  BulkRequest,
  BulkResponse,
  AvailableUpdate,
  CaptureInput,
  CaptureResult,
  CategoriesResponse,
  CheckResult,
  CollectorConfig,
  DeletedResponse,
  DiscoverRequest,
  DiscoverResult,
  DocumentBody,
  DocumentFilters,
  DocumentSummary,
  Hit,
  ListDocumentsQuery,
  ListDocumentsResponse,
  PendingCapture,
  RelatedResponse,
  SearchBody,
  SearchResponse,
  SourceOutcome,
  Stats,
  StreamMessage,
} from "#lib/tauri";
import { defaultConfig, defaultSource, SOURCE_TYPES } from "#lib/tauri";
import type * as TauriApi from "#lib/tauri";

export { defaultConfig, defaultSource, SOURCE_TYPES };

const MOCK_AUTOSTART_KEY = "mem2-collect-autostart";

let mockDaemonRunning = false;

// In-memory stand-in for the OS keyring entry (see setServerApiKey).
let mockKeyringKey: string | null = null;

// In-memory stand-in for the persisted pending capture (see
// writePendingCapture in tauri.ts).
let mockPendingCapture: PendingCapture | null = null;

// Failure toggles for exercising error paths in browser dev:
// ?mock=cancel-picks|fail-keyring|fail-autostart (comma-separated ok).
const mockParams =
  typeof window !== "undefined"
    ? new URLSearchParams(window.location.search)
    : new URLSearchParams();
function mockFlag(name: string): boolean {
  return (mockParams.get("mock") ?? "").split(",").includes(name);
}

// Preview counts stay zero until the first mock poll, like the real
// backend's empty state for never-collected sources.
let mockPolled = false;

function mockConfigView(): CollectorConfig {
  const cfg = clone(mockConfig);
  cfg.server ??= {};
  cfg.server.__keyringTokenSet = mockKeyringKey !== null;
  return cfg;
}

// `?fresh=1` simulates a fresh install (no config file on disk yet) so the
// blocking first-run connection-setup modal appears under `dev:browser`.
const mockFresh = typeof window !== "undefined" && window.location.search.includes("fresh=1");

let mockConfigExists = !mockFresh;

let mockConfig: CollectorConfig = mockFresh
  ? {
      server: {},
      tools: { ocr_mode: "", commands: {}, stt: {} },
      sources: [],
    }
  : {
      server: { url: "http://127.0.0.1:8799", token_env: "MEM2_API_KEY" },
      interval_secs: 300,
      tools: { ocr_mode: "", commands: {}, stt: {} },
      sources: [
        {
          name: "inbox",
          type: "folder",
          path: "~/Documents",
          rules: [{ filename_glob: "*.md", source_type: "note", ext: [] }],
          pdf_passwords: {},
        },
      ],
    };

let mockConfigText = JSON.stringify(mockConfig, null, 2);

const mockSubscribers = new Set<(message: StreamMessage) => void>();

function mockEmit(message: StreamMessage): void {
  for (const cb of [...mockSubscribers]) cb(message);
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

const MOCK_STATS: Stats = { created: 2, updated: 1, duplicate: 1, skipped: 0, failed: 0 };

function mockSourceNames(): string[] {
  const sources = Array.isArray(mockConfig.sources) ? mockConfig.sources : [];
  const names = sources
    .map((s) => s?.name)
    .filter((n): n is string => typeof n === "string" && n.length > 0);
  return names.length > 0 ? names : ["inbox"];
}

function mockPollSequence(totalDelayMs: number): SourceOutcome[] {
  mockPolled = true;
  const running = mockSourceNames();
  const outcomes: SourceOutcome[] = running.map((source) => ({ source, stats: { ...MOCK_STATS } }));
  mockEmit({ kind: "poll-started", source: running[0] ?? "inbox" });
  setTimeout(
    () => {
      mockEmit({ kind: "log", line: "[mock] scanning " + (running[0] ?? "inbox") });
    },
    Math.min(120, totalDelayMs),
  );
  setTimeout(() => {
    for (const outcome of outcomes) {
      mockEmit({ kind: "poll-finished", source: outcome.source, stats: outcome.stats });
    }
    mockEmit({ kind: "log", line: "[mock] poll complete" });
  }, totalDelayMs);
  return outcomes;
}

export async function appInfo(): Promise<AppInfo> {
  return {
    configPath: "~/.config/mem2/collector.yaml (mock)",
    configExists: mockConfigExists,
    platform: "other",
    daemonRunning: mockDaemonRunning,
    automaticUpdatesDisabled: mockFlag("automatic-updates-disabled"),
    configReadOnly: mockFlag("config-read-only"),
  };
}

export async function getConfig(): Promise<{ config: CollectorConfig }> {
  return { config: mockConfigView() };
}

export async function saveConfig(config: CollectorConfig): Promise<{ config: CollectorConfig }> {
  mockConfigExists = true;
  mockConfig = clone(config);
  mockConfigText = JSON.stringify(mockConfig, null, 2);
  return { config: mockConfigView() };
}

export async function getConfigText(): Promise<string> {
  return mockConfigExists ? mockConfigText : "";
}

export async function saveConfigText(text: string): Promise<{ config: CollectorConfig }> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new Error("invalid config: mock expects JSON (the real backend parses YAML)");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new Error("invalid config: expected an object");
  }
  mockConfigExists = true;
  mockConfigText = text;
  mockConfig = parsed as CollectorConfig;
  return { config: mockConfigView() };
}

export async function checkAppUpdate(): Promise<AvailableUpdate | null> {
  return mockFlag("update-available") ? { version: "9.9.9-mock", body: null } : null;
}

export async function downloadAppUpdate(): Promise<void> {
  // No-op in browser dev (no installable bundle to restart into).
}

export async function setServerApiKey(key: string): Promise<void> {
  if (mockFlag("fail-keyring")) throw new Error("mock keyring unavailable");
  mockKeyringKey = key.trim() ? key : null;
}

export async function runCheck(config?: CollectorConfig | null): Promise<CheckResult[]> {
  const effective = config ?? mockConfig;
  const sources = Array.isArray(effective.sources) ? effective.sources : [];
  const names = sources.map((s, i) => s?.name ?? `${s?.type ?? "folder"}-${i + 1}`);
  const url = effective.server?.url?.trim() ?? "";
  const hasToken = !!(
    effective.server?.token?.trim() ||
    effective.server?.token_env?.trim() ||
    mockKeyringKey
  );
  const urlOk = /^https?:\/\/.+/.test(url);
  const results: CheckResult[] = [
    {
      label: "config",
      ok: true,
      message: `${sources.length} source(s) [${names.join(", ")}]`,
    },
    {
      label: `mem2 server ${url}`,
      ok: urlOk && hasToken,
      message: !urlOk
        ? "invalid server URL"
        : !hasToken
          ? "no mem2 API key configured"
          : `reachable at ${url}`,
    },
  ];
  const sttUrl = effective.tools?.stt?.url?.trim();
  if (sttUrl) {
    const sttOk = /^https?:\/\//.test(sttUrl);
    results.push({
      label: "stt api",
      ok: sttOk,
      message: sttOk ? "reachable (HTTP 200)" : "invalid STT URL",
    });
  }
  return results;
}

export async function runOnce(dryRun: boolean): Promise<SourceOutcome[]> {
  mockEmit({ kind: "log", line: "[mock] run once" + (dryRun ? " (dry run)" : "") });
  return mockPollSequence(350);
}

export async function capturePath(
  path: string,
  dryRun: boolean,
  fetchSubtitles: boolean,
  fallbackMetadata: boolean,
): Promise<SourceOutcome> {
  mockEmit({
    kind: "log",
    line:
      "[mock] capture " +
      path +
      (dryRun ? " (dry run)" : "") +
      (fetchSubtitles ? " (fetch subtitles)" : "") +
      (fallbackMetadata ? " (metadata fallback)" : ""),
  });
  const isTakeout = path.toLowerCase().includes("watch-history");
  const outcome: SourceOutcome = {
    source: "capture",
    stats: isTakeout
      ? { created: 2, updated: 0, duplicate: 0, skipped: 0, failed: 0 }
      : { ...MOCK_STATS },
  };
  setTimeout(
    () => mockEmit({ kind: "poll-finished", source: outcome.source, stats: outcome.stats }),
    250,
  );
  return outcome;
}

export async function writePendingCapture(pending: PendingCapture): Promise<void> {
  mockPendingCapture = clone(pending);
}

export async function readPendingCapture(): Promise<PendingCapture | null> {
  return mockPendingCapture ? clone(mockPendingCapture) : null;
}

export async function clearPendingCapture(): Promise<void> {
  mockPendingCapture = null;
}

export async function sourcePreviews(): Promise<
  {
    name: string;
    items: number;
    latestMtimeSecs: number;
    samples: string[];
    path: string | null;
    error: string | null;
  }[]
> {
  const nowSecs = Math.floor(Date.now() / 1000);
  return (Array.isArray(mockConfig.sources) ? mockConfig.sources : []).map((src, i) => ({
    name: src?.name ?? `${src?.type ?? "folder"}-${i + 1}`,
    items: mockPolled ? 128 - i * 37 : 0,
    latestMtimeSecs: mockPolled ? nowSecs - 3600 * (i + 1) : 0,
    samples: mockPolled ? ["notes/hello-world.md", "docs/report.pdf", "ideas/sourdough.md"] : [],
    path: src?.path ?? null,
    error: null,
  }));
}

export async function startDaemon(dryRun: boolean): Promise<void> {
  mockDaemonRunning = true;
  mockEmit({ kind: "log", line: "[mock] daemon started" + (dryRun ? " (dry run)" : "") });
  mockPollSequence(400);
}

export async function stopDaemon(): Promise<void> {
  mockDaemonRunning = false;
  mockEmit({ kind: "log", line: "[mock] daemon stopped" });
}

export async function cancelRun(): Promise<void> {
  mockEmit({ kind: "log", line: "[mock] run cancelled" });
}

export async function daemonStatus(): Promise<boolean> {
  return mockDaemonRunning;
}

export function onPathDrop(_handler: (event: { payload: DragDropEvent }) => void): () => void {
  // No native drag-drop in browser dev; drop support there is via the
  // Browse buttons.
  return () => {};
}

export async function setWindowTheme(
  _theme: Parameters<(typeof TauriApi)["setWindowTheme"]>[0],
): Promise<void> {
  // No native window chrome in browser dev; the theme still applies via
  // tokens.css in the webview.
}

export async function subscribeLogs(cb: (message: StreamMessage) => void): Promise<() => void> {
  mockSubscribers.add(cb);
  return () => {
    mockSubscribers.delete(cb);
  };
}

export async function pickDirectory(): Promise<string | null> {
  return mockFlag("cancel-picks") ? null : "~/Documents";
}

export async function pickFile(): Promise<string | null> {
  return mockFlag("cancel-picks") ? null : "~/Documents/example.md";
}

export async function autostartEnabled(): Promise<boolean> {
  try {
    return localStorage.getItem(MOCK_AUTOSTART_KEY) === "1";
  } catch {
    return false;
  }
}

export async function setAutostart(enabled: boolean): Promise<void> {
  if (mockFlag("fail-autostart")) throw new Error("mock autostart failure");
  try {
    localStorage.setItem(MOCK_AUTOSTART_KEY, enabled ? "1" : "0");
  } catch {
    // Storage unavailable (private mode etc.); the mock stays best-effort.
  }
}

// ---------------------------------------------------------------------------
// Client API mock: a small in-memory document store so the search /
// document / capture pages work under `dev:browser` without a server.
// ---------------------------------------------------------------------------

let mockSeq = 103;

const mockDocs: DocumentBody[] = [
  {
    id: "mock-doc-3",
    seq: 103,
    title: "Sourdough notes",
    url: null,
    external_id: "vault/sourdough.md",
    domain: null,
    source_type: "note",
    summary: "Starter feeding schedule and hydration ratios for the weekly loaf.",
    categories: [
      { kind: "topic", label: "baking" },
      { kind: "durability", label: "timeless" },
    ],
    word_count: 420,
    chunk_count: 3,
    embedded: true,
    embedded_count: 3,
    storage_tier: "full",
    captured_at: "2026-12-10T09:15:00Z",
    updated_at: "2026-12-10T09:15:00Z",
    body: "Feed the starter at 1:2:2 every twelve hours. For the weekly loaf use 75% hydration and a four-hour bulk ferment at room temperature.\n\nThe levain should be mixed the night before and left to mature overnight.",
  },
  {
    id: "mock-doc-2",
    seq: 102,
    title: "Rust async runtime notes",
    url: "https://example.org/rust-async",
    external_id: null,
    domain: "example.org",
    source_type: "web",
    summary: "How the tokio runtime schedules tasks and where blocking calls belong.",
    categories: [{ kind: "topic", label: "programming" }],
    word_count: 1800,
    chunk_count: 9,
    embedded: true,
    embedded_count: 9,
    storage_tier: "full",
    captured_at: "2026-12-08T14:40:00Z",
    updated_at: "2026-12-08T14:40:00Z",
    body: "The tokio runtime is a multi-threaded work-stealing scheduler. Blocking filesystem and CPU-heavy work belongs on blocking threads via spawn_blocking, never directly on async workers.\n\nLiveness: a single blocking call on a worker thread can stall every task scheduled on that thread.",
  },
  {
    id: "mock-doc-1",
    seq: 101,
    title: "Team meeting — December roadmap",
    url: null,
    external_id: "meetings/2026-12-roadmap",
    domain: null,
    source_type: "note",
    summary: "Roadmap priorities for Q1: desktop client first, then sync improvements.",
    categories: [
      { kind: "topic", label: "planning" },
      { kind: "durability", label: "ephemeral" },
      { kind: "language", label: "en" },
    ],
    word_count: 260,
    chunk_count: 2,
    embedded: false,
    embedded_count: 1,
    storage_tier: "full",
    captured_at: "2026-12-05T11:00:00Z",
    updated_at: "2026-12-05T11:00:00Z",
    body: "Decisions: the desktop app becomes a full mem2 client (search, capture, documents) with the collector as one section. Backend API stays the same; the Tauri shell proxies requests with the configured token.",
  },
];

function mockSummary(doc: DocumentBody): DocumentSummary {
  const { body: _body, ...summary } = doc;
  return summary;
}

function mockHit(doc: DocumentBody, matched: Hit["matched"], score: number): Hit {
  return {
    document_id: doc.id,
    seq: doc.seq,
    title: doc.title,
    url: doc.url,
    domain: doc.domain,
    source_type: doc.source_type,
    summary: doc.summary,
    categories: doc.categories,
    snippet: (doc.body ?? doc.summary ?? "").slice(0, 240),
    score,
    matched,
    distance: matched === "text" ? null : 0.42,
    chunk_ordinal: 0,
    captured_at: doc.captured_at,
  };
}

function mockFiltered(filters: DocumentFilters): DocumentBody[] {
  return mockDocs.filter((doc) => {
    if (filters.source_type && doc.source_type !== filters.source_type) return false;
    if (filters.domain && doc.domain !== filters.domain) return false;
    if (filters.since && doc.captured_at < filters.since) return false;
    if (filters.until && doc.captured_at >= filters.until) return false;
    for (const entry of filters.category ?? []) {
      const separator = entry.indexOf(":");
      const kind = entry.slice(0, separator);
      const label = entry.slice(separator + 1);
      if (!doc.categories.some((c) => c.kind === kind && c.label === label)) return false;
    }
    return true;
  });
}

export async function configSchema(): Promise<unknown> {
  return {
    $schema: "https://json-schema.org/draft/2019-09/schema",
    type: "object",
    required: ["server", "sources"],
    properties: {
      server: {
        type: "object",
        description: "Where captures go.",
        required: ["url"],
        properties: {
          url: { type: ["string", "null"], description: "Base URL of your mem2 server." },
          token: { type: ["string", "null"], description: "Bearer token (${VAR} expands)." },
          token_env: { type: ["string", "null"], description: "Env var holding the token." },
        },
      },
      interval_secs: { type: ["integer", "null"], description: "Default poll interval." },
      state_file: { type: ["string", "null"], description: "Local state file path." },
      tools: {
        type: "object",
        properties: {
          ocr_mode: { type: ["string", "null"], description: "auto, force or skip." },
          stt: { type: "object", properties: { url: { type: ["string", "null"] } } },
          commands: { type: "object", additionalProperties: { type: "string" } },
        },
      },
      sources: {
        type: "array",
        items: {
          type: "object",
          required: ["type"],
          properties: {
            name: { type: ["string", "null"], description: "Label used in logs." },
            type: { type: "string", description: "folder, rss, imap, …" },
            path: { type: ["string", "null"], description: "Local folder or file." },
            url: { type: ["string", "null"] },
            interval_secs: { type: ["integer", "null"] },
            rules: { type: "array", items: { type: "object" } },
          },
        },
      },
    },
  };
}

export async function clientSearch(body: SearchBody): Promise<SearchResponse> {
  const query = body.q.trim().toLowerCase();
  const matchedDocs = mockFiltered(body).filter(
    (doc) =>
      !query ||
      [doc.title, doc.summary, doc.body].some((field) =>
        (field ?? "").toLowerCase().includes(query),
      ),
  );
  const matched: Hit["matched"] =
    body.mode === "text" ? "text" : body.mode === "semantic" ? "semantic" : "both";
  const hits = matchedDocs.map((doc, index) => mockHit(doc, matched, 1 - index * 0.05));
  return {
    results: hits.slice(body.offset, body.offset + body.limit),
    total: hits.length,
    limit: body.limit,
    offset: body.offset,
    mode: body.mode,
    query: body.q,
    counts: {
      both: matched === "both" ? hits.length : 0,
      text: matched === "text" ? hits.length : 0,
      semantic: matched === "semantic" ? hits.length : 0,
    },
    degraded: false,
    notes: [],
    took_ms: 3,
  };
}

export async function clientDiscover(
  body: DiscoverRequest,
): Promise<{ results: DiscoverResult[]; tookMs: number }> {
  const query = (body.query ?? "").trim();
  const limit = body.max_results ?? 5;
  return {
    tookMs: 42,
    results: [
      {
        title: `${query} — example article`,
        url: "https://example.org/article",
        content: `An example web result about ${query}, with enough excerpt for the Capture button.`,
        score: 0.9,
      },
      {
        title: "Example reference",
        url: "https://example.net/reference",
        content: "A second mocked web result, farther from the query.",
        score: 0.5,
      },
    ].slice(0, limit),
  };
}

export async function clientListDocuments(
  query: ListDocumentsQuery,
): Promise<ListDocumentsResponse> {
  const filtered = mockFiltered(query).toSorted((a, b) => b.seq - a.seq);
  return {
    documents: filtered.slice(query.offset, query.offset + query.limit).map(mockSummary),
    total: filtered.length,
    limit: query.limit,
    offset: query.offset,
  };
}

export async function clientListCategories(): Promise<CategoriesResponse> {
  const counts = new Map<string, { kind: string; label: string; count: number }>();
  for (const doc of mockDocs) {
    for (const category of doc.categories) {
      const key = `${category.kind}:${category.label}`;
      const entry = counts.get(key) ?? { kind: category.kind, label: category.label, count: 0 };
      entry.count += 1;
      counts.set(key, entry);
    }
  }
  return {
    categories: [...counts.values()].map((entry) => ({
      kind: entry.kind as CategoriesResponse["categories"][number]["kind"],
      label: entry.label,
      count: entry.count,
    })),
  };
}

export async function clientGetDocument(id: string): Promise<DocumentBody> {
  const doc = mockDocs.find((entry) => entry.id === id);
  if (!doc) throw new Error(`HTTP 404: document not found: ${id}`);
  return clone(doc);
}

export async function clientGetRelated(id: string, limit?: number): Promise<RelatedResponse> {
  const others = mockDocs.filter((entry) => entry.id !== id);
  const count = limit ?? 5;
  return {
    document_id: id,
    limit: count,
    related: others.slice(0, count).map((doc) => mockHit(doc, "semantic", 0.5)),
  };
}

export async function clientDeleteDocument(id: string): Promise<DeletedResponse> {
  const index = mockDocs.findIndex((entry) => entry.id === id);
  if (index < 0) throw new Error(`HTTP 404: document not found: ${id}`);
  mockDocs.splice(index, 1);
  return { deleted: 1 };
}

export async function clientBulkDocuments(body: BulkRequest): Promise<BulkResponse> {
  const requested = body.ids ? [...new Set(body.ids)] : null;
  if (!requested && !body.query) throw new Error("provide either ids or query, not both");
  let matchedDocs: DocumentBody[];
  if (requested) {
    matchedDocs = mockDocs.filter((doc) => requested.includes(doc.id));
  } else {
    const query = body.query ?? {};
    const text = query.q?.trim().toLowerCase() ?? "";
    const filters: DocumentFilters = {
      ...(query.source_type ? { source_type: query.source_type } : {}),
      ...(query.domain ? { domain: query.domain } : {}),
      ...(query.since ? { since: query.since } : {}),
      ...(query.until ? { until: query.until } : {}),
      ...(query.category?.length ? { category: query.category } : {}),
    };
    const excluded = new Set(body.exclude_ids ?? []);
    matchedDocs = mockFiltered(filters).filter(
      (doc) =>
        !excluded.has(doc.id) &&
        (!text ||
          [doc.title, doc.summary, doc.body].some((field) =>
            (field ?? "").toLowerCase().includes(text),
          )),
    );
  }
  const matched = requested ? requested.length : matchedDocs.length;
  const ids = new Set(matchedDocs.map((doc) => doc.id));
  for (let index = mockDocs.length - 1; index >= 0; index--) {
    if (ids.has(mockDocs[index].id)) mockDocs.splice(index, 1);
  }
  return {
    operation: body.operation ?? "delete",
    matched,
    deleted: matchedDocs.length,
    missing: matched - matchedDocs.length,
  };
}

// Subset mirror of the Rust proxy's urlcanon derivation, for dev:browser
// only: scheme/host case, default port and fragment are handled by the
// URL parser itself; bare hosts get https, root slash is stripped.
function mockCanonicalUrl(raw: string): string {
  try {
    const url = new URL(/^[a-z][a-z0-9+.-]*:/i.test(raw) ? raw : `https://${raw}`);
    url.hash = "";
    return url.pathname === "/" ? url.href.replace(/\/+$/, "") : url.href;
  } catch {
    return raw;
  }
}

export async function openCollectedFile(_externalId: string): Promise<void> {
  // No-op in the browser mock: there is no local filesystem to reveal in.
}

export async function clientCreateDocument(
  body: CaptureInput,
  idempotencyKey?: string,
): Promise<CaptureResult> {
  if (!body.external_id?.trim() && body.url?.trim()) {
    body = { ...body, external_id: mockCanonicalUrl(body.url.trim()) };
  }
  const existing = mockDocs.find(
    (doc) => (body.external_id && doc.external_id === body.external_id) || doc.body === body.body,
  );
  if (existing) {
    return {
      id: existing.id,
      seq: existing.seq,
      status: "duplicate",
      duplicate: true,
      matched_by: body.external_id ? "external_id" : "content_hash",
      embedded: existing.embedded,
      chunk_count: existing.chunk_count,
      word_count: existing.word_count,
    };
  }
  mockSeq += 1;
  const domain = body.url ? (new URL(body.url).hostname ?? null) : null;
  const doc: DocumentBody = {
    id: `mock-doc-${mockSeq}`,
    seq: mockSeq,
    title: body.title ?? null,
    url: body.url ?? null,
    external_id: body.external_id ?? null,
    domain,
    source_type: body.source_type ?? "note",
    summary: body.body.slice(0, 160),
    categories: [],
    word_count: body.body.split(/\s+/).filter(Boolean).length,
    chunk_count: 1,
    embedded: true,
    embedded_count: 1,
    storage_tier: "full",
    captured_at: "2026-12-12T00:00:00Z",
    updated_at: "2026-12-12T00:00:00Z",
    body: body.body,
  };
  mockDocs.unshift(doc);
  void idempotencyKey;
  return {
    id: doc.id,
    seq: doc.seq,
    status: "created",
    duplicate: false,
    matched_by: "none",
    embedded: true,
    chunk_count: 1,
    word_count: doc.word_count,
  };
}

// Compile-time parity with the real backend contract: adding, removing,
// or re-signaturing a command in tauri.ts without updating this mock
// fails `svelte-check` instead of surfacing at browser-dev runtime.
const _mockParity: typeof TauriApi = {
  appInfo,
  getConfig,
  saveConfig,
  getConfigText,
  saveConfigText,
  runCheck,
  setServerApiKey,
  checkAppUpdate,
  downloadAppUpdate,
  runOnce,
  capturePath,
  writePendingCapture,
  readPendingCapture,
  clearPendingCapture,
  sourcePreviews,
  configSchema,
  startDaemon,
  stopDaemon,
  cancelRun,
  daemonStatus,
  subscribeLogs,
  onPathDrop,
  setWindowTheme,
  pickDirectory,
  pickFile,
  autostartEnabled,
  setAutostart,
  clientSearch,
  clientDiscover,
  clientListDocuments,
  clientListCategories,
  clientGetDocument,
  clientGetRelated,
  clientDeleteDocument,
  clientBulkDocuments,
  openCollectedFile,
  clientCreateDocument,
  SOURCE_TYPES,
  defaultConfig,
  defaultSource,
};
void _mockParity;
