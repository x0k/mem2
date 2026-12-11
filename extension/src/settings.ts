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
  UrlPatternInput,
  UrlTest,
} from "./types";
import { canonicalize } from "./urlcanon";

export const SETTINGS_KEY = "mem2.settings";
export const LAST_KEY = "mem2.last";
export const SEEN_KEY = "mem2.seen";
export const SKIP_KEY = "mem2.skips";
export const AUTH_BLOCK_KEY = "mem2.auth-block";

export const DEFAULT_MIN_CHARS = 500;
export const DEFAULT_MIN_PARAGRAPHS = 2;
export const DEFAULT_MAX_LINK_DENSITY = 0.55;
/** Longest custom decision prompt the pipeline stores and sends. */
export const MAX_DECISION_PROMPT = 2000;
const PIPELINE_NODE_KINDS = new Set<PipelineNodeKind>([
  "entry",
  "url",
  "seen",
  "quality",
  "decision",
  "capture",
  "skip",
]);

/** Kinds that were stored by older versions and are migrated on parse. */
const LEGACY_NODE_KINDS = new Set([
  "youtube",
  "switch",
  "registry",
  "min-chars",
  "blocklist",
  "allowlist",
]);

/** Fixed ids of the two pre-wired global list matchers. */
export const GLOBAL_BLOCKLIST_ID = "blocklist";
export const GLOBAL_ALLOWLIST_ID = "allowlist";

/** The blocklist matcher is the one that also checks uploaded site lists. */
export function isGlobalBlocklist(node: PipelineNode): boolean {
  return (
    node.kind === "url" && (node.id === GLOBAL_BLOCKLIST_ID || node.label === "Global blocklist")
  );
}

const FILTER_HANDLES: Partial<Record<PipelineNodeKind, string[]>> = {
  url: ["match", "else"],
  seen: ["pass", "fail"],
  quality: ["pass", "fail"],
  decision: ["keep", "skip", "unsure"],
  entry: ["out"],
};

/** The URL patterns a YouTube URL matcher ships with in the default graph. */
export const YOUTUBE_PATTERNS = [
  "*://*.youtube.com/watch*",
  "*://youtube.com/watch*",
  "*://*.youtube.com/shorts/*",
  "*://youtube.com/shorts/*",
  "*://*.youtube.com/live/*",
  "*://youtube.com/live/*",
  "*://*.youtube.com/embed/*",
  "*://youtube.com/embed/*",
  "*://youtu.be/*",
];

function stringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.map((entry) => String(entry).trim()).filter(Boolean);
}

function clampInt(value: unknown, fallback: number, min: number, max: number): number {
  const number = Number(value);
  return Number.isFinite(number) ? Math.min(max, Math.max(min, Math.round(number))) : fallback;
}

function clampNumber(value: unknown, fallback: number, min: number, max: number): number {
  const number = Number(value);
  return Number.isFinite(number) ? Math.min(max, Math.max(min, number)) : fallback;
}

/**
 * The initial graph. The blocklist comes first so a blocked page never touches
 * the visit bucket. Everything else passes the bucket and then the allowlist: a
 * match captures at once, and the rest runs YouTube, readability, and the
 * decision model.
 */
export function defaultPipeline(): Pipeline {
  const nodes: PipelineNode[] = [
    {
      id: "blocklist",
      kind: "url",
      position: { x: 280, y: 120 },
      label: "Global blocklist",
      patterns: [],
    },
    {
      id: "allowlist",
      kind: "url",
      position: { x: 860, y: 300 },
      label: "Global allowlist",
      patterns: [],
    },
    {
      id: "entry",
      kind: "entry",
      position: { x: 0, y: 240 },
      label: "Page loaded",
    },
    {
      id: "seen",
      kind: "seen",
      position: { x: 560, y: 240 },
      label: "Visit bucket",
    },
    {
      id: "youtube",
      kind: "url",
      position: { x: 1140, y: 160 },
      label: "YouTube video",
      patterns: [...YOUTUBE_PATTERNS],
    },
    {
      id: "quality",
      kind: "quality",
      position: { x: 1400, y: 320 },
      label: "Readability",
      minChars: DEFAULT_MIN_CHARS,
      minParagraphs: DEFAULT_MIN_PARAGRAPHS,
      maxLinkDensity: DEFAULT_MAX_LINK_DENSITY,
    },
    {
      id: "decision",
      kind: "decision",
      position: { x: 1660, y: 320 },
      label: "Decision model",
    },
    {
      id: "capture",
      kind: "capture",
      position: { x: 1920, y: 200 },
      label: "Capture",
    },
    {
      id: "skip",
      kind: "skip",
      position: { x: 1920, y: 500 },
      label: "Skip",
    },
  ];

  const edges: PipelineEdge[] = [];
  const connect = (source: string, target: string, sourceHandle: string): void => {
    edges.push({
      id: `${source}-${sourceHandle}-${target}`,
      source,
      target,
      sourceHandle,
    });
  };

  connect("entry", "blocklist", "out");
  connect("blocklist", "skip", "match");
  connect("blocklist", "seen", "else");
  connect("seen", "allowlist", "pass");
  connect("seen", "skip", "fail");
  connect("allowlist", "capture", "match");
  connect("allowlist", "youtube", "else");
  connect("youtube", "capture", "match");
  connect("youtube", "quality", "else");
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
  // Visits to the same URL closer together than this are one encounter bucket:
  // only the first one captures. 0 means once per browser session; the server
  // also dedupes unchanged content.
  recaptureMinutes: 60,
  // Settings stay local until the person turns on the Backup tab's sync switch.
  autoSync: false,
  pipeline: defaultPipeline(),
};

interface LegacyCase {
  id: string;
  label?: string;
  patterns: string[];
}

/**
 * The stored shape of a node before migration. It is a superset of the current
 * `PipelineNode`: older versions had YouTube, switch, registry and min-chars
 * nodes, plus an `action` flag on URL rules.
 */
interface StoredNode {
  id: string;
  kind: string;
  position: { x: number; y: number };
  label?: string;
  patterns?: string[];
  action?: "allow" | "block";
  cases?: LegacyCase[];
  allowPatterns?: string[];
  minChars?: number;
  minParagraphs?: number;
  maxLinkDensity?: number;
  prompt?: string;
  reason?: string;
}

const MAX_SWITCH_CASES = 24;
const CASE_ID = /^[A-Za-z0-9_-]{1,40}$/;

function parseCases(value: unknown): LegacyCase[] {
  if (value === undefined) return [];
  if (!Array.isArray(value)) {
    throw new Error("A switch node's cases must be an array.");
  }
  const seen = new Set<string>();
  const cases: LegacyCase[] = [];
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

function parseStoredNode(value: unknown): StoredNode {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A pipeline node must be an object.");
  }
  const raw = value as Record<string, unknown>;
  const id = String(raw.id || "").trim();
  if (!id) throw new Error("A pipeline node needs an id.");
  const kind = String(raw.kind || "").trim();
  if (!PIPELINE_NODE_KINDS.has(kind as PipelineNodeKind) && !LEGACY_NODE_KINDS.has(kind)) {
    throw new Error(`Unknown pipeline node kind: ${kind}`);
  }
  const position = raw.position as Record<string, unknown> | undefined;
  const x = Number(position && position.x);
  const y = Number(position && position.y);
  if (!Number.isFinite(x) || !Number.isFinite(y)) {
    throw new Error(`Pipeline node ${id} needs a position.`);
  }

  const node: StoredNode = {
    id,
    kind,
    position: { x, y },
    label: raw.label === undefined ? undefined : String(raw.label).slice(0, 80),
  };
  if (kind === "url" || kind === "blocklist" || kind === "allowlist") {
    node.patterns = stringList(raw.patterns);
  }
  if (kind === "url" && (raw.action === "allow" || raw.action === "block")) {
    // An `action` means this URL node predates the matcher rewrite.
    node.action = raw.action;
  }
  if (kind === "switch") {
    node.cases = parseCases(raw.cases);
  }
  if (kind === "registry") {
    node.allowPatterns = stringList(raw.allowPatterns);
  }
  if (kind === "min-chars" || kind === "quality") {
    node.minChars = clampInt(raw.minChars, 0, 0, 1_000_000);
    node.minParagraphs = clampInt(raw.minParagraphs, DEFAULT_MIN_PARAGRAPHS, 0, 1_000);
    node.maxLinkDensity = clampNumber(raw.maxLinkDensity, DEFAULT_MAX_LINK_DENSITY, 0, 1);
  }
  if (kind === "decision") {
    const prompt = String(raw.prompt || "")
      .trim()
      .slice(0, MAX_DECISION_PROMPT);
    if (prompt) node.prompt = prompt;
  }
  if (kind === "skip") {
    const reason = String(raw.reason || "")
      .trim()
      .slice(0, 160);
    if (reason) node.reason = reason;
  }
  return node;
}

function parseEdge(value: unknown, nodeIds: Set<string>): PipelineEdge {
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
  if (!nodeIds.has(source) || !nodeIds.has(target)) {
    throw new Error(`Pipeline edge ${id} points at a missing node.`);
  }
  const edge: PipelineEdge = { id, source, target };
  if (raw.sourceHandle !== undefined && raw.sourceHandle !== null) {
    edge.sourceHandle = String(raw.sourceHandle);
  }
  return edge;
}

function toPipelineNode(node: StoredNode): PipelineNode {
  // One-time rename: older graphs labelled the visit-bucket node "Recapture window".
  const label =
    node.kind === "seen" && node.label === "Recapture window" ? "Visit bucket" : node.label;
  const base = {
    id: node.id,
    position: { ...node.position },
    ...(label !== undefined ? { label } : {}),
  };
  switch (node.kind) {
    case "entry":
    case "seen":
    case "capture":
      return { ...base, kind: node.kind };
    case "decision":
      return {
        ...base,
        kind: "decision",
        ...(node.prompt ? { prompt: node.prompt } : {}),
      };
    case "url":
      return { ...base, kind: "url", patterns: [...(node.patterns || [])] };
    case "quality":
      return {
        ...base,
        kind: "quality",
        minChars: node.minChars || 0,
        minParagraphs: node.minParagraphs ?? DEFAULT_MIN_PARAGRAPHS,
        maxLinkDensity: node.maxLinkDensity ?? DEFAULT_MAX_LINK_DENSITY,
      };
    case "skip":
      return { ...base, kind: "skip", ...(node.reason ? { reason: node.reason } : {}) };
    default:
      throw new Error(`Unknown pipeline node kind: ${node.kind}`);
  }
}

function uniqueNodeId(base: string, used: Set<string>): string {
  let id = base;
  for (let suffix = 2; used.has(id); suffix += 1) id = `${base}-${suffix}`;
  used.add(id);
  return id;
}

function uniqueEdgeId(source: string, handle: string, target: string, used: Set<string>): string {
  const base = `${source}-${handle}-${target}`;
  let id = base;
  for (let suffix = 2; used.has(id); suffix += 1) id = `${base}-${suffix}`;
  used.add(id);
  return id;
}

function isStoredLegacy(node: StoredNode): boolean {
  return LEGACY_NODE_KINDS.has(node.kind) || (node.kind === "url" && node.action !== undefined);
}

/**
 * Rewrites the graphs older versions stored. Switch nodes become a chain of URL
 * matchers (case N's "Not matched" feeds case N+1), a registry node is dropped
 * because uploaded site lists are checked by the global blocklist, and YouTube
 * and min-chars fold into URL matcher and Readability. Edges keep their targets;
 * only the handles change where the node's meaning was inverted.
 */
function migrateLegacyNodes(
  nodes: StoredNode[],
  edges: PipelineEdge[],
): { nodes: PipelineNode[]; edges: PipelineEdge[]; allowPatterns: string[] } {
  const order = nodes.map((node) => node.id);
  const byId = new Map<string, PipelineNode>();
  const allowPatterns: string[] = [];
  const usedNodeIds = new Set(nodes.map((node) => node.id));
  const usedEdgeIds = new Set(edges.map((edge) => edge.id));
  let allEdges = edges.map((edge) => ({ ...edge }));

  for (const node of nodes) {
    if (!isStoredLegacy(node)) byId.set(node.id, toPipelineNode(node));
  }

  const ensureSkip = (): string => {
    const existing = [...byId.values()].find((node) => node.kind === "skip");
    if (existing) return existing.id;
    const id = uniqueNodeId("skip-legacy", usedNodeIds);
    byId.set(id, { id, kind: "skip", position: { x: 0, y: 0 }, label: "Skip" });
    order.push(id);
    return id;
  };

  // Legacy nodes that no longer need a node of their own (the registry) are
  // dropped; edges landing on them are redirected to their replacement.
  const dropped = new Map<string, string>();
  const resolve = (id: string): string => {
    let current = id;
    const seen = new Set<string>();
    while (dropped.has(current) && !seen.has(current)) {
      seen.add(current);
      current = dropped.get(current) as string;
    }
    return current;
  };
  const targetId = (target: string | undefined): string => {
    if (!target) return ensureSkip();
    return resolve(target);
  };
  const addEdge = (source: string, handle: string, target: string): void => {
    allEdges.push({
      id: uniqueEdgeId(source, handle, target, usedEdgeIds),
      source,
      target,
      sourceHandle: handle,
    });
  };

  for (const node of nodes) {
    if (!isStoredLegacy(node)) continue;
    const outgoing = allEdges.filter((edge) => edge.source === node.id);
    allEdges = allEdges.filter((edge) => edge.source !== node.id);
    const target = (handle: string): string | undefined =>
      outgoing.find((edge) => (edge.sourceHandle || "") === handle)?.target;

    if (node.kind === "blocklist" || node.kind === "allowlist") {
      // These were separate kinds in an intermediate version. They are plain
      // URL matcher nodes now; their match/else edges stay valid as they are.
      byId.set(node.id, {
        id: node.id,
        kind: "url",
        position: { ...node.position },
        label: node.label || (node.kind === "blocklist" ? "Global blocklist" : "Global allowlist"),
        patterns: [...(node.patterns || [])],
      });
      allEdges.push(...outgoing);
      continue;
    }

    if (node.kind === "youtube") {
      byId.set(node.id, {
        id: node.id,
        kind: "url",
        position: { ...node.position },
        label: node.label || "YouTube video",
        patterns: [...YOUTUBE_PATTERNS],
      });
      addEdge(node.id, "match", targetId(target("pass")));
      addEdge(node.id, "else", targetId(target("fail")));
      continue;
    }

    if (node.kind === "min-chars") {
      byId.set(node.id, {
        id: node.id,
        kind: "quality",
        position: { ...node.position },
        ...(node.label ? { label: node.label } : {}),
        minChars: node.minChars || 0,
        minParagraphs: DEFAULT_MIN_PARAGRAPHS,
        maxLinkDensity: DEFAULT_MAX_LINK_DENSITY,
      });
      addEdge(node.id, "pass", targetId(target("pass")));
      if (target("fail")) addEdge(node.id, "fail", targetId(target("fail")));
      continue;
    }

    if (node.kind === "url") {
      const allow = node.action === "allow";
      byId.set(node.id, {
        id: node.id,
        kind: "url",
        position: { ...node.position },
        ...(node.label ? { label: node.label } : {}),
        patterns: [...(node.patterns || [])],
      });
      addEdge(node.id, "match", targetId(target(allow ? "pass" : "fail")));
      const other = target(allow ? "fail" : "pass");
      if (other) addEdge(node.id, "else", targetId(other));
      continue;
    }

    if (node.kind === "registry") {
      // The global blocklist checks uploaded lists now. Keep the registry's
      // explicit allow overrides by folding them into the global allowlist,
      // and reconnect incoming edges to the "not listed" target.
      allowPatterns.push(...(node.allowPatterns || []));
      dropped.set(node.id, targetId(target("pass")));
      continue;
    }

    // switch: one URL matcher per case, chained through Not matched.
    const cases = node.cases || [];
    if (!cases.length) {
      byId.set(node.id, {
        id: node.id,
        kind: "url",
        position: { ...node.position },
        label: node.label || "URL matcher",
        patterns: [],
      });
      const fallback = targetId(target("default"));
      addEdge(node.id, "match", fallback);
      addEdge(node.id, "else", fallback);
      continue;
    }
    const caseIds: string[] = [];
    cases.forEach((entry, index) => {
      const id = index === 0 ? node.id : uniqueNodeId(`${node.id}-case-${index + 1}`, usedNodeIds);
      caseIds.push(id);
      if (index > 0) order.push(id);
      byId.set(id, {
        id,
        kind: "url",
        position: { x: node.position.x + index * 280, y: node.position.y },
        label: entry.label || `Case ${index + 1}`,
        patterns: [...entry.patterns],
      });
    });
    const fallback = targetId(target("default"));
    cases.forEach((entry, index) => {
      const id = caseIds[index];
      addEdge(id, "match", targetId(target(`case-${entry.id}`)));
      addEdge(id, "else", index + 1 < caseIds.length ? caseIds[index + 1] : fallback);
    });
  }

  for (const edge of allEdges) {
    edge.target = resolve(edge.target);
  }

  const migratedNodes = order
    .map((id) => byId.get(id))
    .filter((node): node is PipelineNode => Boolean(node));
  return { nodes: migratedNodes, edges: allEdges, allowPatterns };
}

/**
 * Re-adds the two global list matchers to a graph that lost them. They are
 * ordinary URL matcher nodes with fixed ids: a blocklist match skips at once, an
 * allowlist match captures at once, and everything else continues. When the
 * graph already starts with a visit bucket, it is kept between the lists, so a
 * blocklisted page skips before the bucket and an allowlist capture still
 * respects it.
 */
export function ensureGlobalLists(pipeline: Pipeline): Pipeline {
  const findList = (id: string, label: string): PipelineNode | undefined =>
    pipeline.nodes.find((node) => node.id === id || (node.kind === "url" && node.label === label));
  const existingBlocklist = findList(GLOBAL_BLOCKLIST_ID, "Global blocklist");
  const existingAllowlist = findList(GLOBAL_ALLOWLIST_ID, "Global allowlist");
  if (existingBlocklist && existingAllowlist) return pipeline;

  const entry = pipeline.nodes.find((node) => node.kind === "entry");
  if (!entry) return pipeline;

  const usedNodeIds = new Set(pipeline.nodes.map((node) => node.id));
  const usedEdgeIds = new Set(pipeline.edges.map((edge) => edge.id));
  const createList = (
    id: string,
    label: string,
    position: { x: number; y: number },
  ): PipelineNode => ({
    id: uniqueNodeId(id, usedNodeIds),
    kind: "url",
    position,
    label,
    patterns: [],
  });

  const blocklist =
    existingBlocklist ||
    createList(GLOBAL_BLOCKLIST_ID, "Global blocklist", {
      x: entry.position.x + 280,
      y: entry.position.y - 140,
    });
  const allowlist =
    existingAllowlist ||
    createList(GLOBAL_ALLOWLIST_ID, "Global allowlist", {
      x: entry.position.x + 560,
      y: entry.position.y + 140,
    });

  // Existing list nodes keep their patterns and labels; only their edges are
  // rewritten so the chain is reachable from the entry again.
  const listIds = new Set([blocklist.id, allowlist.id]);
  const nodes = pipeline.nodes.filter((node) => !listIds.has(node.id));
  let edges = pipeline.edges.filter(
    (edge) => !listIds.has(edge.source) && !listIds.has(edge.target),
  );

  const outEdge = edges.find(
    (edge) => edge.source === entry.id && (edge.sourceHandle || "") === "out",
  );
  edges = edges.filter((edge) => edge !== outEdge);
  const head = outEdge?.target;

  // Keep a visit bucket that already follows the entry between the lists: a
  // blocklisted page skips before the bucket, and an allowlist capture still
  // respects it.
  const seen =
    head !== undefined ? nodes.find((node) => node.id === head && node.kind === "seen") : undefined;
  let tail = head;
  if (seen) {
    const seenPass = edges.find(
      (edge) => edge.source === seen.id && (edge.sourceHandle || "") === "pass",
    );
    if (seenPass) {
      tail = seenPass.target;
      edges = edges.filter((edge) => edge !== seenPass);
    } else {
      tail = undefined;
    }
  }

  const downstream = nodes.filter((node) => node !== seen);
  const fallback =
    downstream.find((node) => node.kind === "seen") ||
    downstream.find((node) => node.kind === "quality") ||
    downstream.find((node) => node.kind === "capture") ||
    downstream.find((node) => node.kind === "skip");

  let skip = nodes.find((node) => node.kind === "skip");
  if (!skip) {
    skip = {
      id: uniqueNodeId("skip", usedNodeIds),
      kind: "skip",
      position: { x: entry.position.x + 560, y: entry.position.y + 260 },
      label: "Skip",
    };
    nodes.push(skip);
  }
  const capture = nodes.find((node) => node.kind === "capture");

  nodes.push(blocklist, allowlist);

  const addEdge = (source: string, handle: string, target: string): void => {
    edges.push({
      id: uniqueEdgeId(source, handle, target, usedEdgeIds),
      source,
      target,
      sourceHandle: handle,
    });
  };
  const next = tail || fallback?.id || skip.id;
  addEdge(entry.id, "out", blocklist.id);
  addEdge(blocklist.id, "match", skip.id);
  addEdge(blocklist.id, "else", seen ? seen.id : allowlist.id);
  if (seen) addEdge(seen.id, "pass", allowlist.id);
  addEdge(allowlist.id, "match", capture ? capture.id : next);
  addEdge(allowlist.id, "else", next);

  return { version: 1, nodes, edges };
}

/** Adds the registry's legacy allow overrides to the global allowlist. */
function addAllowlistPatterns(pipeline: Pipeline, patterns: string[]): Pipeline {
  const extra = [...new Set(patterns)];
  return {
    ...pipeline,
    nodes: pipeline.nodes.map((node) => {
      if (node.kind !== "url") return node;
      if (node.id !== GLOBAL_ALLOWLIST_ID && node.label !== "Global allowlist") return node;
      return { ...node, patterns: [...new Set([...node.patterns, ...extra])] };
    }),
  };
}

/** Parses a stored pipeline, migrates older node kinds and rejects bad graphs. */
export function parsePipeline(value: unknown): Pipeline {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A pipeline must be an object.");
  }
  const raw = value as Record<string, unknown>;
  if (!Array.isArray(raw.nodes) || !Array.isArray(raw.edges)) {
    throw new Error("A pipeline needs nodes and edges arrays.");
  }
  const nodes = raw.nodes.map(parseStoredNode);
  const nodeIds = new Set<string>();
  for (const node of nodes) {
    if (nodeIds.has(node.id)) {
      throw new Error(`Duplicate pipeline node id: ${node.id}`);
    }
    nodeIds.add(node.id);
  }
  const edges = raw.edges.map((edge) => parseEdge(edge, nodeIds));
  const migrated = migrateLegacyNodes(nodes, edges);
  let pipeline = ensureGlobalLists({ version: 1, nodes: migrated.nodes, edges: migrated.edges });
  if (migrated.allowPatterns.length) {
    pipeline = addAllowlistPatterns(pipeline, migrated.allowPatterns);
  }
  const errors = validatePipeline(pipeline);
  if (errors.length) throw new Error(errors[0]);
  return pipeline;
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
    const handles = FILTER_HANDLES[source.kind];
    if (!handles) {
      errors.push(`${source.kind} node ${source.id} cannot have outgoing edges.`);
    } else if (!handles.includes(edge.sourceHandle || "")) {
      errors.push(`${source.kind} node ${source.id} has no "${edge.sourceHandle || ""}" output.`);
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
  }

  for (const node of pipeline.nodes) {
    if (node.kind === "url") {
      for (const pattern of node.patterns) {
        if (!compilePattern(pattern)) {
          errors.push(`Not a usable URLPattern on ${node.label || node.id}: ${pattern}`);
        }
      }
    }
    if (!FILTER_HANDLES[node.kind]) continue;
    if (node.kind === "entry") {
      if (!usedHandles.has(`${node.id}:out`)) {
        errors.push("The entry node needs an outgoing edge.");
      }
    } else if (node.kind === "decision") {
      if (!usedHandles.has(`${node.id}:keep`)) {
        errors.push("The decision node needs a Keep edge.");
      }
      if (!usedHandles.has(`${node.id}:skip`)) {
        errors.push("The decision node needs a Skip edge.");
      }
    } else if (node.kind === "url") {
      if (!usedHandles.has(`${node.id}:match`)) {
        errors.push(`The URL matcher ${node.label || node.id} needs a Matched edge.`);
      }
    } else if (!usedHandles.has(`${node.id}:pass`)) {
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

/** The readability thresholds of the first quality node, for the popup summary. */
export function pipelineQuality(pipeline: Pipeline): {
  minChars: number;
  minParagraphs: number;
  maxLinkDensity: number;
} {
  const node = pipeline.nodes.find((entry) => entry.kind === "quality");
  if (node?.kind !== "quality") {
    return { minChars: 0, minParagraphs: 0, maxLinkDensity: 1 };
  }
  return {
    minChars: node.minChars,
    minParagraphs: node.minParagraphs,
    maxLinkDensity: node.maxLinkDensity,
  };
}

export async function getSettings(): Promise<Settings> {
  const stored = await browser.storage.local.get(SETTINGS_KEY);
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
    delaySeconds: clampInt(raw.delaySeconds, DEFAULT_SETTINGS.delaySeconds, 0, 15),
    recaptureMinutes: clampInt(raw.recaptureMinutes, DEFAULT_SETTINGS.recaptureMinutes, 0, 10_080),
    autoSync: raw.autoSync === undefined ? false : Boolean(raw.autoSync),
    pipeline,
  };
}

export async function saveSettings(settings: Settings): Promise<void> {
  await browser.storage.local.set({ [SETTINGS_KEY]: settings });
}

/// A stable, non-reversible fingerprint of a server and API key. It remembers
/// which credential the server rejected without keeping a second copy of the
/// key, and a new server URL is a different credential.
export async function keyFingerprint(key: string, serverUrl: string): Promise<string> {
  const bytes = new TextEncoder().encode(
    `${String(serverUrl || "").replace(/\/+$/, "")}\n${String(key || "")}`,
  );
  try {
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    return [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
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
    const stored = await browser.storage.local.get(AUTH_BLOCK_KEY);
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
export async function blockAuth(key: string, serverUrl: string, message: string): Promise<void> {
  try {
    await browser.storage.local.set({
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
    await browser.storage.local.remove(AUTH_BLOCK_KEY);
  } catch (_) {
    // Best effort: a stale block clears on the next key change.
  }
}

/// The active block, or null when there is none or the configured key or
/// server changed.
export async function authBlocked(key: string, serverUrl: string): Promise<AuthBlock | null> {
  const block = await readAuthBlock();
  if (!block) return null;
  if (block.fingerprint !== (await keyFingerprint(key, serverUrl))) {
    await clearAuthBlock();
    return null;
  }
  return block;
}

async function clearAuthBlockIfChanged(key: string, serverUrl: string): Promise<void> {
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

/// Canonical key for page identity and the "already captured" map.
///
/// Uses the shared `urlcanon` crate, so the key this extension sends as
/// `external_id` is the same canonical form the server knows. Bare hosts are
/// rejected here: a tab URL is always absolute, and accepting `example.com` would
/// let a malformed page claim a document it has nothing to do with.
export function normalizedUrl(raw: unknown): string {
  const url = parseUrl(raw);
  if (!url) return "";
  return canonicalize(url.href) || "";
}

export function isPrivateHost(hostname: string): boolean {
  const host = String(hostname || "")
    .toLowerCase()
    .replace(/^\[|\]$/g, "");
  if (host === "localhost" || host.endsWith(".localhost") || host.endsWith(".local")) {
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

// browser.storage.session clears when the browser closes, which is exactly the
// lifetime we want for "already captured in this session".
const memorySeen = new Map<string, number>();

// The seen map is a single object in session storage, so every write is a
// read-modify-write of the whole map. Concurrent captures for different URLs
// would otherwise read the same snapshot and lose all but the last write.
// Serialise the writes behind one promise chain; reads stay unlocked snapshots.
let seenWriteChain: Promise<void> = Promise.resolve();

function serializeSeenWrite<T>(task: () => Promise<T>): Promise<T> {
  const run = seenWriteChain.then(task, task);
  seenWriteChain = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

async function readSeen(): Promise<Record<string, number>> {
  try {
    const stored = await browser.storage.session.get(SEEN_KEY);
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
    await browser.storage.session.set({ [SEEN_KEY]: seen });
  } catch (_) {
    // Fall through to memory.
  }
  memorySeen.clear();
  for (const [key, value] of Object.entries(seen)) memorySeen.set(key, value);
}

async function touchSeen(keys: string[]): Promise<void> {
  if (!keys.length) return;
  await serializeSeenWrite(() => touchSeenUnlocked(keys));
}

async function touchSeenUnlocked(keys: string[]): Promise<void> {
  const seen = await readSeen();
  const now = Date.now();
  for (const key of keys) seen[key] = now;
  const pruned = Object.fromEntries(
    Object.entries(seen)
      .sort((a, b) => b[1] - a[1])
      .slice(0, 500),
  );
  await writeSeen(pruned);
}

/**
 * Groups visits into encounter buckets. A bucket is a run of visits separated by
 * less than `minutes`: the first visit is `new`, every visit inside the bucket
 * is `same`. `refresh` extends an existing bucket, so a page left open or
 * reloaded repeatedly does not drift into a new encounter. It never creates a
 * bucket: a new visit is recorded by `markSeen` only after the capture succeeds,
 * so a page that was skipped by another rule can try again on its next visit.
 * Previews read without refreshing.
 */
export async function visitBucket(
  urls: string | string[],
  minutes: number,
  refresh = false,
): Promise<"new" | "same"> {
  const keys = (Array.isArray(urls) ? urls : [urls]).map(normalizedUrl).filter(Boolean);
  if (!keys.length) return "new";
  const seen = await readSeen();
  const last = Math.max(0, ...keys.map((key) => seen[key] || 0));
  const same = last > 0 && (minutes <= 0 || Date.now() - last < minutes * 60_000);
  if (refresh && same) await touchSeen(keys);
  return same ? "same" : "new";
}

/// Records a visit without consulting the bucket. Used after a capture and after
/// a permanent rejection, both of which should keep the page quiet for a while.
export async function markSeen(urls: string | string[]): Promise<void> {
  const keys = (Array.isArray(urls) ? urls : [urls]).map(normalizedUrl).filter(Boolean);
  if (!keys.length) return;
  await touchSeen(keys);
  for (const key of keys) await clearSkipped(key);
}

// The last automatic skip, per URL, so the popup can explain a page that looks
// readable but was not captured. This is session state, not a setting.
const memorySkips = new Map<string, SkipEntry>();

// Same whole-map read-modify-write race as the seen map; serialise skip writes
// behind their own chain.
let skipWriteChain: Promise<void> = Promise.resolve();

function serializeSkipWrite<T>(task: () => Promise<T>): Promise<T> {
  const run = skipWriteChain.then(task, task);
  skipWriteChain = run.then(
    () => undefined,
    () => undefined,
  );
  return run;
}

async function readSkips(): Promise<Record<string, SkipEntry>> {
  try {
    const stored = await browser.storage.session.get(SKIP_KEY);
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
    await browser.storage.session.set({ [SKIP_KEY]: skips });
  } catch (_) {
    // Fall through to memory.
  }
  memorySkips.clear();
  for (const [key, value] of Object.entries(skips)) memorySkips.set(key, value);
}

export async function markSkipped(url: string, reason: string): Promise<void> {
  if (!url) return;
  await serializeSkipWrite(() => markSkippedUnlocked(url, reason));
}

async function markSkippedUnlocked(url: string, reason: string): Promise<void> {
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
  await serializeSkipWrite(async () => {
    const skips = await readSkips();
    if (!(url in skips)) return;
    delete skips[url];
    await writeSkips(skips);
  });
}

export async function recordLast(entry: Omit<LastCapture, "at">): Promise<void> {
  try {
    await browser.storage.local.set({
      [LAST_KEY]: { ...entry, at: Date.now() },
    });
  } catch (_) {
    // Last-capture feedback is optional.
  }
}

export async function readLast(): Promise<LastCapture | null> {
  try {
    const stored = await browser.storage.local.get(LAST_KEY);
    const last = stored[LAST_KEY];
    return last && typeof last === "object" ? (last as LastCapture) : null;
  } catch (_) {
    return null;
  }
}
