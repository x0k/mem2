// Shared settings, filtering and small storage helpers.
//
// Imported by background.ts (as a module) and options.ts. The extraction
// functions in adapters/ deliberately do not import anything: they are
// serialised into the page by chrome.scripting.

import type {
  AuthBlock,
  LastCapture,
  Pipeline,
  PipelineEdge,
  PipelineNode,
  PipelineNodeKind,
  Settings,
  SkipEntry,
  SwitchCase,
  UrlPatternInput,
  UrlTest,
} from "./types";

export const SETTINGS_KEY = "mem2.settings";
export const LAST_KEY = "mem2.last";
export const SEEN_KEY = "mem2.seen";
export const SKIP_KEY = "mem2.skips";
export const AUTH_BLOCK_KEY = "mem2.auth-block";

const DEFAULT_MIN_CHARS = 500;
const PIPELINE_NODE_KINDS = new Set<PipelineNodeKind>([
  "entry",
  "url",
  "switch",
  "registry",
  "youtube",
  "seen",
  "min-chars",
  "quality",
  "decision",
  "capture",
  "skip",
]);

const FILTER_HANDLES: Partial<Record<PipelineNodeKind, string[]>> = {
  url: ["pass", "fail"],
  registry: ["pass", "fail"],
  youtube: ["pass", "fail"],
  seen: ["pass", "fail"],
  "min-chars": ["pass", "fail"],
  quality: ["pass", "fail"],
  decision: ["keep", "skip", "unsure"],
  entry: ["out"],
};

function stringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.map((entry) => String(entry).trim()).filter(Boolean);
}

function clampInt(
  value: unknown,
  fallback: number,
  min: number,
  max: number,
): number {
  const number = Number(value);
  return Number.isFinite(number)
    ? Math.min(max, Math.max(min, Math.round(number)))
    : fallback;
}

/**
 * The initial graph. It starts with the recapture window, then a site switch
 * sends YouTube to its own branch while everything else goes through the
 * readability gate and the decision model. Only nodes that do something are
 * included: there is no empty blocklist or registry node. Quick site rules
 * from the popup add a blocklist node when they need one.
 */
export function defaultPipeline(): Pipeline {
  const nodes: PipelineNode[] = [
    {
      id: "entry",
      kind: "entry",
      position: { x: 0, y: 220 },
      label: "Page loaded",
    },
    {
      id: "seen",
      kind: "seen",
      position: { x: 260, y: 220 },
      label: "Recapture window",
    },
    {
      id: "switch",
      kind: "switch",
      position: { x: 520, y: 220 },
      label: "Site",
      cases: [
        {
          id: "youtube",
          label: "YouTube",
          patterns: [
            "*://*.youtube.com/*",
            "*://youtube.com/*",
            "*://youtu.be/*",
            "*://*.youtube-nocookie.com/*",
            "*://youtube-nocookie.com/*",
          ],
        },
      ],
    },
    {
      id: "youtube",
      kind: "youtube",
      position: { x: 790, y: 40 },
      label: "YouTube video",
    },
    {
      id: "quality",
      kind: "quality",
      position: { x: 790, y: 260 },
      label: "Readability",
      minChars: DEFAULT_MIN_CHARS,
    },
    {
      id: "decision",
      kind: "decision",
      position: { x: 1050, y: 260 },
      label: "Decision model",
    },
    {
      id: "capture",
      kind: "capture",
      position: { x: 1310, y: 150 },
      label: "Capture",
    },
    {
      id: "skip",
      kind: "skip",
      position: { x: 1310, y: 460 },
      label: "Skip",
    },
  ];

  const edges: PipelineEdge[] = [];
  const connect = (
    source: string,
    target: string,
    sourceHandle: string,
  ): void => {
    edges.push({
      id: `${source}-${sourceHandle}-${target}`,
      source,
      target,
      sourceHandle,
    });
  };

  connect("entry", "seen", "out");
  connect("seen", "switch", "pass");
  connect("seen", "skip", "fail");
  connect("switch", "youtube", "case-youtube");
  connect("switch", "quality", "default");
  connect("youtube", "capture", "pass");
  connect("youtube", "skip", "fail");
  connect("quality", "decision", "pass");
  connect("quality", "skip", "fail");
  connect("decision", "capture", "keep");
  connect("decision", "capture", "unsure");
  connect("decision", "skip", "skip");

  return { version: 1, nodes, edges };
}

export const DEFAULT_SETTINGS: Settings = {
  serverUrl: "http://127.0.0.1:8799",
  apiKey: "",
  // Automatic capture is the point of the extension. It stays idle until an API
  // key is set; the pipeline decides which pages qualify.
  autoCapture: true,
  // Give client-rendered pages a moment to settle before extracting.
  delaySeconds: 2,
  // Do not auto-capture the same URL again within this window. 0 means once per
  // browser session; the server also dedupes unchanged content.
  recaptureMinutes: 60,
  pipeline: defaultPipeline(),
};

const MAX_SWITCH_CASES = 24;
const CASE_ID = /^[A-Za-z0-9_-]{1,40}$/;

function parseSwitchCases(value: unknown): SwitchCase[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) {
    throw new Error("A switch node's cases must be an array.");
  }
  const seen = new Set<string>();
  const cases: SwitchCase[] = [];
  for (const entry of value) {
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
      throw new Error("A switch case must be an object.");
    }
    const raw = entry as Record<string, unknown>;
    const id = String(raw.id || "").trim();
    if (!id || !CASE_ID.test(id)) {
      throw new Error("A switch case needs a short id (letters, digits, - or _).");
    }
    if (seen.has(id)) {
      throw new Error(`Duplicate switch case id: ${id}`);
    }
    seen.add(id);
    const label = raw.label === undefined ? "" : String(raw.label).trim().slice(0, 80);
    cases.push({
      id,
      ...(label ? { label } : {}),
      patterns: stringList(raw.patterns),
    });
    if (cases.length >= MAX_SWITCH_CASES) break;
  }
  return cases;
}

function parseNode(value: unknown): PipelineNode {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A pipeline node must be an object.");
  }
  const raw = value as Record<string, unknown>;
  const id = String(raw.id || "").trim();
  if (!id) throw new Error("A pipeline node needs an id.");
  const kind = String(raw.kind || "") as PipelineNodeKind;
  if (!PIPELINE_NODE_KINDS.has(kind)) {
    throw new Error(`Unknown pipeline node kind: ${kind}`);
  }
  const position = raw.position as Record<string, unknown> | undefined;
  const x = Number(position && position.x);
  const y = Number(position && position.y);
  if (!Number.isFinite(x) || !Number.isFinite(y)) {
    throw new Error(`Pipeline node ${id} needs a position.`);
  }

  const node: PipelineNode = {
    id,
    kind,
    position: { x, y },
    label: raw.label === undefined ? undefined : String(raw.label).slice(0, 80),
  };
  if (kind === "url") {
    node.action = raw.action === "allow" ? "allow" : "block";
    node.patterns = stringList(raw.patterns);
  }
  if (kind === "switch") {
    node.cases = parseSwitchCases(raw.cases);
  }
  if (kind === "registry") {
    node.allowPatterns = stringList(raw.allowPatterns);
  }
  if (kind === "min-chars" || kind === "quality") {
    node.minChars = clampInt(raw.minChars, 0, 0, 1_000_000);
  }
  if (kind === "skip") {
    const reason = String(raw.reason || "").trim().slice(0, 160);
    if (reason) node.reason = reason;
  }
  return node;
}

function parseEdge(value: unknown, nodes: Map<string, PipelineNode>): PipelineEdge {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A pipeline edge must be an object.");
  }
  const raw = value as Record<string, unknown>;
  const id = String(raw.id || "").trim();
  const source = String(raw.source || "").trim();
  const target = String(raw.target || "").trim();
  if (!id || !source || !target) {
    throw new Error("A pipeline edge needs an id, source and target.");
  }
  if (!nodes.has(source) || !nodes.has(target)) {
    throw new Error(`Pipeline edge ${id} points at a missing node.`);
  }
  const edge: PipelineEdge = { id, source, target };
  if (raw.sourceHandle !== undefined && raw.sourceHandle !== null) {
    edge.sourceHandle = String(raw.sourceHandle);
  }
  return edge;
}

/** Parses a stored pipeline and rejects malformed graphs. */
export function parsePipeline(value: unknown): Pipeline {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A pipeline must be an object.");
  }
  const raw = value as Record<string, unknown>;
  if (!Array.isArray(raw.nodes) || !Array.isArray(raw.edges)) {
    throw new Error("A pipeline needs nodes and edges arrays.");
  }
  const nodes = raw.nodes.map(parseNode);
  const byId = new Map<string, PipelineNode>();
  for (const node of nodes) {
    if (byId.has(node.id)) {
      throw new Error(`Duplicate pipeline node id: ${node.id}`);
    }
    byId.set(node.id, node);
  }
  const edges = raw.edges.map((edge) => parseEdge(edge, byId));
  const pipeline: Pipeline = { version: 1, nodes, edges };
  const errors = validatePipeline(pipeline);
  if (errors.length) throw new Error(errors[0]);
  return pipeline;
}

function switchHandles(node: PipelineNode): string[] {
  return [...(node.cases || []).map((entry) => `case-${entry.id}`), "default"];
}

/** Human-readable problems, in the order the editor should show them. */
export function validatePipeline(pipeline: Pipeline): string[] {
  const errors: string[] = [];
  const byId = new Map<string, PipelineNode>();
  for (const node of pipeline.nodes) {
    if (byId.has(node.id)) {
      errors.push(`Duplicate node id: ${node.id}`);
    }
    byId.set(node.id, node);
  }
  const entries = pipeline.nodes.filter((node) => node.kind === "entry");
  if (entries.length !== 1) {
    errors.push(`The pipeline needs exactly one entry node (found ${entries.length}).`);
  }
  if (!pipeline.nodes.some((node) => node.kind === "capture")) {
    errors.push("The pipeline needs a Capture terminal.");
  }

  const edgeIds = new Set<string>();
  const usedHandles = new Set<string>();
  for (const edge of pipeline.edges) {
    if (edgeIds.has(edge.id)) errors.push(`Duplicate edge id: ${edge.id}`);
    edgeIds.add(edge.id);
    const source = byId.get(edge.source);
    const target = byId.get(edge.target);
    if (!source || !target) {
      errors.push(`Edge ${edge.id} points at a missing node.`);
      continue;
    }
    const handles =
      source.kind === "switch"
        ? switchHandles(source)
        : FILTER_HANDLES[source.kind];
    if (!handles) {
      errors.push(`${source.kind} node ${source.id} cannot have outgoing edges.`);
    } else if (!handles.includes(edge.sourceHandle || "")) {
      errors.push(
        `${source.kind} node ${source.id} has no "${edge.sourceHandle || ""}" output.`,
      );
    }
    const handleKey = `${source.id}:${edge.sourceHandle || ""}`;
    if (usedHandles.has(handleKey)) {
      errors.push(
        `${source.kind} node ${source.id} has more than one "${edge.sourceHandle}" edge.`,
      );
    }
    usedHandles.add(handleKey);
    if (target.kind === "entry") {
      errors.push("The entry node cannot be a target.");
    }
    if (source.kind === "url") {
      for (const pattern of source.patterns || []) {
        if (!compilePattern(pattern)) {
          errors.push(`Not a usable URLPattern on ${source.label || source.id}: ${pattern}`);
        }
      }
    }
    if (source.kind === "registry") {
      for (const pattern of source.allowPatterns || []) {
        if (!compilePattern(pattern)) {
          errors.push(`Not a usable URLPattern on ${source.label || source.id}: ${pattern}`);
        }
      }
    }
    if (source.kind === "switch") {
      for (const entry of source.cases || []) {
        for (const pattern of entry.patterns || []) {
          if (!compilePattern(pattern)) {
            errors.push(
              `Not a usable URLPattern on ${source.label || source.id} (${entry.label || entry.id}): ${pattern}`,
            );
          }
        }
      }
    }
  }

  for (const node of pipeline.nodes) {
    if (node.kind === "switch") {
      const ids = new Set<string>();
      for (const entry of node.cases || []) {
        const id = String(entry.id || "").trim();
        if (!id) {
          errors.push(`A switch case on ${node.label || node.id} has no id.`);
        } else if (ids.has(id)) {
          errors.push(
            `Duplicate switch case id on ${node.label || node.id}: ${id}`,
          );
        }
        ids.add(id);
      }
      if (!usedHandles.has(`${node.id}:default`)) {
        errors.push(
          `The switch node ${node.label || node.id} needs an Other edge.`,
        );
      }
      continue;
    }
    const handles = FILTER_HANDLES[node.kind];
    if (!handles) continue;
    if (node.kind === "entry" && !usedHandles.has(`${node.id}:out`)) {
      errors.push("The entry node needs an outgoing edge.");
    }
    if (node.kind === "decision") {
      if (!usedHandles.has(`${node.id}:keep`)) {
        errors.push("The decision node needs a Keep edge.");
      }
      if (!usedHandles.has(`${node.id}:skip`)) {
        errors.push("The decision node needs a Skip edge.");
      }
    } else if (node.kind !== "entry" && !usedHandles.has(`${node.id}:pass`)) {
      errors.push(`${node.kind} node ${node.label || node.id} needs a Pass edge.`);
    }
  }

  // Cycles would make execution depend on an arbitrary step limit.
  const visiting = new Set<string>();
  const visited = new Set<string>();
  const outgoing = new Map<string, PipelineEdge[]>();
  for (const edge of pipeline.edges) {
    const list = outgoing.get(edge.source) || [];
    list.push(edge);
    outgoing.set(edge.source, list);
  }
  const visit = (id: string): void => {
    if (visiting.has(id)) {
      errors.push(`The pipeline contains a cycle at ${id}.`);
      return;
    }
    if (visited.has(id)) return;
    visiting.add(id);
    for (const edge of outgoing.get(id) || []) visit(edge.target);
    visiting.delete(id);
    visited.add(id);
  };
  for (const node of pipeline.nodes) visit(node.id);

  return [...new Set(errors)];
}

/** The first character threshold in the graph, for the popup quality summary. */
export function pipelineMinChars(pipeline: Pipeline): number {
  const node = pipeline.nodes.find(
    (entry) => entry.kind === "quality" || entry.kind === "min-chars",
  );
  return node ? node.minChars || 0 : 0;
}

export async function getSettings(): Promise<Settings> {
  const stored = await chrome.storage.local.get(SETTINGS_KEY);
  const raw = (stored[SETTINGS_KEY] || {}) as Record<string, unknown>;
  const serverUrl = String(raw.serverUrl || DEFAULT_SETTINGS.serverUrl)
    .trim()
    .replace(/\/+$/, "");
  const apiKey = String(raw.apiKey || "").trim();
  // A changed key or server invalidates a stale "revoked" block, so the outbox
  // may retry against the new configuration.
  await clearAuthBlockIfChanged(apiKey, serverUrl);

  let pipeline: Pipeline;
  try {
    pipeline = parsePipeline(raw.pipeline ?? defaultPipeline());
  } catch (_) {
    // A corrupt stored graph must not break capture.
    pipeline = defaultPipeline();
  }

  return {
    serverUrl,
    apiKey,
    autoCapture: raw.autoCapture === undefined ? true : Boolean(raw.autoCapture),
    delaySeconds: clampInt(
      raw.delaySeconds,
      DEFAULT_SETTINGS.delaySeconds,
      0,
      15,
    ),
    recaptureMinutes: clampInt(
      raw.recaptureMinutes,
      DEFAULT_SETTINGS.recaptureMinutes,
      0,
      10_080,
    ),
    pipeline,
  };
}

export async function saveSettings(settings: Settings): Promise<void> {
  await chrome.storage.local.set({ [SETTINGS_KEY]: settings });
}

/// A stable, non-reversible fingerprint of a server and API key. It remembers
/// which credential the server rejected without keeping a second copy of the
/// key, and a new server URL is a different credential.
export async function keyFingerprint(
  key: string,
  serverUrl: string,
): Promise<string> {
  const bytes = new TextEncoder().encode(
    `${String(serverUrl || "").replace(/\/+$/, "")}\n${String(key || "")}`,
  );
  try {
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    return [...new Uint8Array(digest)]
      .map((byte) => byte.toString(16).padStart(2, "0"))
      .join("");
  } catch (_) {
    // Extension contexts have WebCrypto; the fallback only keeps the block
    // functional if a stripped-down browser ever lacks it.
    let hash = 0;
    for (const byte of bytes) hash = (hash * 31 + byte) >>> 0;
    return `fallback-${hash.toString(16)}`;
  }
}

export async function readAuthBlock(): Promise<AuthBlock | null> {
  try {
    const stored = await chrome.storage.local.get(AUTH_BLOCK_KEY);
    const block = stored[AUTH_BLOCK_KEY];
    if (!block || typeof block !== "object") return null;
    const value = block as Record<string, unknown>;
    return {
      fingerprint: String(value.fingerprint || ""),
      message: String(value.message || ""),
      at: Number(value.at) || 0,
    };
  } catch (_) {
    return null;
  }
}

/// Remembers that the server rejected this key. The outbox stays queued but
/// stops retrying until the key changes, so a revoked key cannot spin.
export async function blockAuth(
  key: string,
  serverUrl: string,
  message: string,
): Promise<void> {
  try {
    await chrome.storage.local.set({
      [AUTH_BLOCK_KEY]: {
        fingerprint: await keyFingerprint(key, serverUrl),
        message: String(message || "").slice(0, 240),
        at: Date.now(),
      },
    });
  } catch (_) {
    // A failed write only means retries continue; the next failure retries it.
  }
}

export async function clearAuthBlock(): Promise<void> {
  try {
    await chrome.storage.local.remove(AUTH_BLOCK_KEY);
  } catch (_) {
    // Best effort: a stale block clears on the next key change.
  }
}

/// The active block, or null when there is none or the configured key or
/// server changed.
export async function authBlocked(
  key: string,
  serverUrl: string,
): Promise<AuthBlock | null> {
  const block = await readAuthBlock();
  if (!block) return null;
  if (block.fingerprint !== (await keyFingerprint(key, serverUrl))) {
    await clearAuthBlock();
    return null;
  }
  return block;
}

async function clearAuthBlockIfChanged(
  key: string,
  serverUrl: string,
): Promise<void> {
  const block = await readAuthBlock();
  if (block && block.fingerprint !== (await keyFingerprint(key, serverUrl))) {
    await clearAuthBlock();
  }
}

export function parseUrl(raw: unknown): URL | null {
  try {
    const url = new URL(String(raw || ""));
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    return url;
  } catch (_) {
    return null;
  }
}

/// Canonical key for the "already captured" map: no fragment, otherwise as-is.
export function normalizedUrl(raw: unknown): string {
  const url = parseUrl(raw);
  if (!url) return "";
  url.hash = "";
  return url.href;
}

export function isPrivateHost(hostname: string): boolean {
  const host = String(hostname || "")
    .toLowerCase()
    .replace(/^\[|\]$/g, "");
  if (
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local")
  ) {
    return true;
  }
  if (host === "::1" || host === "0.0.0.0") return true;
  if (/^(fc|fd|fe8|fe9|fea|feb)[0-9a-f]*:/.test(host)) return true;

  const v4 = host.match(/^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/);
  if (!v4) return false;
  const a = Number(v4[1]);
  const b = Number(v4[2]);
  if ([a, b, Number(v4[3]), Number(v4[4])].some((n) => n > 255)) return false;
  return (
    a === 10 ||
    a === 127 ||
    (a === 169 && b === 254) ||
    (a === 192 && b === 168) ||
    (a === 172 && b >= 16 && b <= 31)
  );
}

/// Compiles a URLPattern test. Strings must be full URLPattern patterns such as
/// `*://example.com/*`; objects are `URLPatternInit` dictionaries. There is no
/// bare-host shorthand: `{ hostname: "example.com" }` and
/// `{ hostname: "*.example.com" }` are separate patterns, as they are in
/// URLPattern itself.
export function compilePattern(pattern: unknown): UrlTest | null {
  const input = typeof pattern === "string" ? pattern.trim() : pattern;
  if (!input || (typeof input !== "string" && typeof input !== "object")) {
    return null;
  }
  try {
    const compiled = new URLPattern(input as UrlPatternInput);
    return (url: string) => compiled.test(url);
  } catch (_) {
    return null;
  }
}

/// A pattern as it should appear in a message. Objects would otherwise render as
/// `[object Object]`.
export function patternLabel(pattern: UrlPatternInput): string {
  return typeof pattern === "string" ? pattern : JSON.stringify(pattern);
}

export function matchingPattern(list: string[], url: string): string | null {
  for (const pattern of list) {
    const test = compilePattern(pattern);
    if (test && test(url)) return pattern;
  }
  return null;
}

// chrome.storage.session clears when the browser closes, which is exactly the
// lifetime we want for "already captured in this session".
const memorySeen = new Map<string, number>();

async function readSeen(): Promise<Record<string, number>> {
  try {
    const stored = await chrome.storage.session.get(SEEN_KEY);
    const value = stored[SEEN_KEY];
    if (value && typeof value === "object") {
      return value as Record<string, number>;
    }
  } catch (_) {
    // Older Chrome or no session storage: fall back to the in-memory map.
  }
  return Object.fromEntries(memorySeen);
}

async function writeSeen(seen: Record<string, number>): Promise<void> {
  try {
    await chrome.storage.session.set({ [SEEN_KEY]: seen });
  } catch (_) {
    // Fall through to memory.
  }
  memorySeen.clear();
  for (const [key, value] of Object.entries(seen)) memorySeen.set(key, value);
}

export async function seenRecently(
  url: string,
  minutes: number,
): Promise<boolean> {
  if (!url) return false;
  const seen = await readSeen();
  const at = seen[url];
  if (!at) return false;
  if (minutes <= 0) return true;
  return Date.now() - at < minutes * 60_000;
}

export async function markSeen(url: string): Promise<void> {
  if (!url) return;
  const seen = await readSeen();
  seen[url] = Date.now();
  const pruned = Object.fromEntries(
    Object.entries(seen)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 500),
  );
  await writeSeen(pruned);
  await clearSkipped(url);
}

// The last automatic skip, per URL, so the popup can explain a page that looks
// readable but was not captured. This is session state, not a setting.
const memorySkips = new Map<string, SkipEntry>();

async function readSkips(): Promise<Record<string, SkipEntry>> {
  try {
    const stored = await chrome.storage.session.get(SKIP_KEY);
    const value = stored[SKIP_KEY];
    if (value && typeof value === "object") {
      return value as Record<string, SkipEntry>;
    }
  } catch (_) {
    // Fall back to memory.
  }
  return Object.fromEntries(memorySkips);
}

async function writeSkips(skips: Record<string, SkipEntry>): Promise<void> {
  try {
    await chrome.storage.session.set({ [SKIP_KEY]: skips });
  } catch (_) {
    // Fall through to memory.
  }
  memorySkips.clear();
  for (const [key, value] of Object.entries(skips)) memorySkips.set(key, value);
}

export async function markSkipped(url: string, reason: string): Promise<void> {
  if (!url) return;
  const skips = await readSkips();
  skips[url] = { at: Date.now(), reason: String(reason || "").slice(0, 160) };
  const pruned = Object.fromEntries(
    Object.entries(skips)
      .sort((a, b) => b[1].at - a[1].at)
      .slice(0, 300),
  );
  await writeSkips(pruned);
}

export async function readSkipped(url: string): Promise<SkipEntry | null> {
  if (!url) return null;
  const skips = await readSkips();
  const entry = skips[url];
  if (!entry) return null;
  if (Date.now() - entry.at > 24 * 60 * 60 * 1000) return null;
  return entry;
}

export async function clearSkipped(url: string): Promise<void> {
  if (!url) return;
  const skips = await readSkips();
  if (!(url in skips)) return;
  delete skips[url];
  await writeSkips(skips);
}

export async function recordLast(entry: Omit<LastCapture, "at">): Promise<void> {
  try {
    await chrome.storage.local.set({ [LAST_KEY]: { ...entry, at: Date.now() } });
  } catch (_) {
    // Last-capture feedback is optional.
  }
}

export async function readLast(): Promise<LastCapture | null> {
  try {
    const stored = await chrome.storage.local.get(LAST_KEY);
    const last = stored[LAST_KEY];
    return last && typeof last === "object" ? (last as LastCapture) : null;
  } catch (_) {
    return null;
  }
}
