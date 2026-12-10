// The consolidation policy graph: the server-side mirror of the editor.
//
// The server validates the stored graph, but the editor runs the same rules so
// Save can be disabled and the user sees what is missing before a round trip.

// Types only: this module is imported by unit tests and by the server-side
// validation mirror, so it must not pull the SvelteFlow runtime into Node.
import type { Edge, Node } from "@xyflow/svelte";

import type { CategoryKind } from "./types";

export { SOURCE_TYPES } from "./types";

export type PolicyNodeKind =
  | "entry"
  | "domain"
  | "url"
  | "source"
  | "category"
  | "readability"
  | "visits"
  | "age"
  | "model"
  | "settle"
  | "remove"
  | "defer";

/** Where a `settle` terminal puts the document: pointer (`semantic`) or `stub`. */
export type SettleTo = "semantic" | "stub";
export type ModelInput = "metadata" | "gist" | "excerpt";
export type AgeBasis = "first_capture" | "last_capture";

export interface PolicyPosition {
  x: number;
  y: number;
}

export interface PolicyNode {
  id: string;
  kind: PolicyNodeKind;
  position: PolicyPosition;
  label?: string;
  /** `domain` nodes: hostnames, matched on the domain and its subdomains. */
  domains?: string[];
  /** `url` nodes: substrings matched against the URL past the host. */
  paths?: string[];
  /** `readability` nodes: minimum reported characters for the match branch. */
  minChars?: number;
  /** `readability` nodes: minimum reported paragraphs for the match branch. */
  minParagraphs?: number;
  /** `readability` nodes: maximum link density (percent) for the match branch. */
  maxLinkDensity?: number;
  /** `source` nodes: capture source types. */
  sourceTypes?: string[];
  /** `category` nodes: which fixed question to branch on. */
  categoryKind?: string;
  /** `category` nodes: labels of that kind that take the match branch. */
  categoryLabels?: string[];
  /** `visits` nodes: minimum encounter count for the matching branch. */
  visits?: number;
  /** `age` nodes: minimum whole days since the chosen capture. */
  ageDays?: number;
  /** `age` nodes: measure from the first or the last capture. */
  ageSince?: AgeBasis;
  /** `model` nodes: how much of the document the question carries. */
  input?: ModelInput;
  /** `model` nodes: extra guidance appended to the fixed instructions. */
  prompt?: string;
  /** `model` nodes: optional model id passed to the proxy. */
  model?: string;
  /** `defer` nodes: days to keep the text before the graph runs again. */
  deferDays?: number;
  /** `settle` nodes: which tier to settle at. Defaults to `semantic`. */
  settleTo?: SettleTo;
}

export interface PolicyEdge {
  id: string;
  source: string;
  target: string;
  sourceHandle?: string;
}

export interface Policy {
  version: 1;
  nodes: PolicyNode[];
  edges: PolicyEdge[];
}

export const POLICY_VERSION = 1;
export const MAX_NODES = 64;
export const MAX_PROMPT_CHARS = 2_000;
export const MAX_MODEL_CHARS = 200;
export const MAX_VISITS = 1_000_000;
export const MAX_AGE_DAYS = 36_500;
export const MAX_DEFER_DAYS = 36_500;
export const MAX_URL_PATHS = 100;
export const MAX_READABILITY_CHARS = 10_000_000;
export const MAX_READABILITY_PARAGRAPHS = 100_000;
export const MAX_CATEGORY_LABELS = 12;
export const MAX_CATEGORY_LABEL_CHARS = 32;

/**
 * The fixed categorization vocabulary, mirroring `server/src/categorize.rs`.
 * The server owns these kinds and labels; the editor only offers them.
 */
export interface CategoryKindDef {
  kind: CategoryKind;
  label: string;
  variants: string[];
}

export const CATEGORY_KINDS: CategoryKindDef[] = [
  {
    kind: "topic",
    label: "Topic",
    variants: ["technology", "science", "health", "money", "culture", "other"],
  },
  { kind: "durability", label: "Durability", variants: ["evergreen", "ephemeral"] },
  {
    kind: "language",
    label: "Language",
    variants: ["english", "german", "french", "spanish", "russian", "chinese", "other"],
  },
];

/** The vocabulary entry for one kind slug, if the fixed set has one. */
export function categoryKindDef(kind: string | undefined): CategoryKindDef | undefined {
  return CATEGORY_KINDS.find((def) => def.kind === kind);
}

const POLICY_KINDS: readonly string[] = [
  "entry",
  "domain",
  "url",
  "source",
  "category",
  "readability",
  "visits",
  "age",
  "model",
  "settle",
  "remove",
  "defer",
];

const MODEL_INPUTS: readonly string[] = ["metadata", "gist", "excerpt"];
const AGE_BASES: readonly string[] = ["first_capture", "last_capture"];

export const ENTRY_OUT = "out";
export const MATCH = "match";
export const ELSE = "else";
export const KEEP = "keep";
export const DEMOTE = "demote";
export const UNSURE = "unsure";

export interface NodeGroup {
  label: string;
  kinds: PolicyNodeKind[];
}

/** The Add menu. Entry is pinned; every other kind, demote included, is addable and removable. */
export const NODE_GROUPS: NodeGroup[] = [
  {
    label: "Checks",
    kinds: ["domain", "url", "source", "category", "readability", "visits", "age"],
  },
  { label: "Judgement", kinds: ["model"] },
  { label: "Outcomes", kinds: ["settle", "defer", "remove"] },
];

export interface OutputHandle {
  id: string;
  label: string;
}

const OUTPUTS: Partial<Record<PolicyNodeKind, OutputHandle[]>> = {
  entry: [{ id: ENTRY_OUT, label: "Start review" }],
  domain: [
    { id: MATCH, label: "Matches" },
    { id: ELSE, label: "Otherwise" },
  ],
  url: [
    { id: MATCH, label: "Matches" },
    { id: ELSE, label: "Otherwise" },
  ],
  readability: [
    { id: MATCH, label: "Readable" },
    { id: ELSE, label: "Not readable" },
  ],
  source: [
    { id: MATCH, label: "Matches" },
    { id: ELSE, label: "Otherwise" },
  ],
  category: [
    { id: MATCH, label: "Matches" },
    { id: ELSE, label: "Otherwise" },
  ],
  visits: [
    { id: MATCH, label: "At least" },
    { id: ELSE, label: "Fewer" },
  ],
  age: [
    { id: MATCH, label: "Older" },
    { id: ELSE, label: "Newer" },
  ],
  model: [
    { id: KEEP, label: "Keep text" },
    { id: DEMOTE, label: "Demote" },
    { id: UNSURE, label: "Unsure" },
  ],
};

export function outputsFor(node: PolicyNode): OutputHandle[] {
  return OUTPUTS[node.kind] ?? [];
}

export function handleLabel(node: PolicyNode, handle: string): string {
  return outputsFor(node).find((output) => output.id === handle)?.label ?? handle;
}

export function kindLabel(kind: PolicyNodeKind): string {
  switch (kind) {
    case "entry":
      return "Entry point";
    case "domain":
      return "Domain";
    case "url":
      return "URL path";
    case "source":
      return "Source type";
    case "category":
      return "Category";
    case "readability":
      return "Readability";
    case "visits":
      return "Visit count";
    case "age":
      return "Age";
    case "model":
      return "Model review";
    case "settle":
      return "Settle document";
    case "remove":
      return "Remove document";
    case "defer":
      return "Defer review";
    default:
      // Unknown kinds can arrive from a newer server; show the raw kind
      // rather than crashing or going blank.
      return String(kind);
  }
}

export function nodeLabel(node: PolicyNode): string {
  return node.label || kindLabel(node.kind);
}

export function nodeSummary(node: PolicyNode): string {
  switch (node.kind) {
    case "entry":
      return "the start of every review";
    case "domain": {
      const domains = cleanList(node.domains ?? []).map((domain) =>
        domain.replace(/^\./, "").toLowerCase(),
      );
      if (!domains.length) return "no domains yet";
      if (domains.length === 1) return domains[0];
      return `${domains[0]} +${domains.length - 1}`;
    }
    case "url": {
      const paths = cleanList(node.paths ?? []);
      if (!paths.length) return "no URL parts yet";
      if (paths.length === 1) return paths[0];
      return `${paths[0]} +${paths.length - 1}`;
    }
    case "source": {
      const types = cleanList(node.sourceTypes ?? []);
      return types.length ? types.join(", ") : "no source types yet";
    }
    case "category": {
      const labels = cleanList(node.categoryLabels ?? []);
      const kind = (node.categoryKind ?? "durability").trim().toLowerCase();
      if (!labels.length) return `no ${kind} labels yet`;
      return `${kind}: ${labels[0]}${labels.length > 1 ? ` +${labels.length - 1}` : ""}`;
    }
    case "readability": {
      const paragraphs = Math.trunc(Number(node.minParagraphs ?? 2));
      const density = Math.trunc(Number(node.maxLinkDensity ?? 55));
      const chars = Math.trunc(Number(node.minChars ?? 0));
      const base = `≥${paragraphs} paragraphs · ≤${density}% links`;
      return chars > 0 ? `${base} · ≥${chars} chars` : base;
    }
    case "visits": {
      const threshold = Math.trunc(Number(node.visits ?? 0));
      return threshold > 0
        ? `at least ${threshold} capture${threshold === 1 ? "" : "s"}`
        : "no threshold yet";
    }
    case "age": {
      const threshold = Math.trunc(Number(node.ageDays ?? 0));
      const since = node.ageSince === "first_capture" ? "first" : "last";
      return threshold > 0
        ? `${threshold} day${threshold === 1 ? "" : "s"} since the ${since} capture`
        : "no age yet";
    }
    case "model": {
      const input = inputLabel(node.input);
      return node.prompt ? `${input} · custom prompt` : input;
    }
    case "settle":
      return node.settleTo === "stub" ? "title, URL and gist only" : "URL, title, gist and vectors";
    case "remove":
      return "nothing survives";
    case "defer": {
      const days = Math.trunc(Number(node.deferDays ?? 0));
      if (days <= 0) return "no delay yet";
      if (days >= MAX_DEFER_DAYS) return "hold the full text";
      return `review again in ${days} day${days === 1 ? "" : "s"}`;
    }
  }
}

export function inputLabel(input: ModelInput | undefined): string {
  switch (input) {
    case "excerpt":
      return "metadata, gist and excerpt";
    case "gist":
      return "metadata and gist";
    default:
      return "metadata only";
  }
}

const DEFAULT_NODES: PolicyNode[] = [
  { id: "entry", kind: "entry", position: { x: 0, y: 240 } },
  {
    id: "age",
    kind: "age",
    position: { x: 340, y: 240 },
    ageDays: 7,
    ageSince: "last_capture",
  },
  { id: "settle", kind: "settle", settleTo: "semantic", position: { x: 680, y: 240 } },
  { id: "defer", kind: "defer", position: { x: 680, y: 480 }, deferDays: 7 },
];

/** The server's default: demote prose at age 7. Verbatim captures never
 * reach the graph; the worker settles them as-is. */
export function defaultPolicy(): Policy {
  return {
    version: POLICY_VERSION,
    nodes: DEFAULT_NODES.map((node) => ({ ...node, position: { ...node.position } })),
    edges: [
      {
        id: "entry-out-age",
        source: "entry",
        target: "age",
        sourceHandle: ENTRY_OUT,
      },
      {
        id: "age-match-settle",
        source: "age",
        target: "settle",
        sourceHandle: MATCH,
      },
      {
        id: "age-else-defer",
        source: "age",
        target: "defer",
        sourceHandle: ELSE,
      },
    ],
  };
}

export function newNode(kind: PolicyNodeKind, position: PolicyPosition): PolicyNode {
  const base = { id: `${kind}-${randomId()}`, kind, position };
  switch (kind) {
    case "domain":
      return { ...base, domains: [] };
    case "url":
      return { ...base, paths: [] };
    case "readability":
      return { ...base, minChars: 0, minParagraphs: 2, maxLinkDensity: 55 };
    case "source":
      return { ...base, sourceTypes: [] };
    case "category":
      return { ...base, categoryKind: "durability", categoryLabels: [] };
    case "visits":
      return { ...base, visits: 2 };
    case "age":
      return { ...base, ageDays: 7, ageSince: "last_capture" };
    case "model":
      return { ...base, input: "gist" };
    case "defer":
      return { ...base, deferDays: 7 };
    case "settle":
      return { ...base, settleTo: "semantic" };
    case "remove":
      return base;
    default:
      return base;
  }
}

/** Trimmed, de-duplicated form of the edited graph, ready to send. */
export function normalisePolicy(policy: Policy): Policy {
  return {
    version: POLICY_VERSION,
    nodes: policy.nodes.map((node) => {
      const out: PolicyNode = {
        ...node,
        position: { x: Number(node.position?.x) || 0, y: Number(node.position?.y) || 0 },
      };
      const label = cleanOptional(out.label);
      if (label) out.label = label;
      else delete out.label;
      if (out.kind === "domain") {
        out.domains = distinct(
          (out.domains ?? []).map((domain) =>
            domain.trim().replace(/^\.+/, "").replace(/\.+$/, "").toLowerCase(),
          ),
        );
      }
      if (out.kind === "url") {
        out.paths = distinct((out.paths ?? []).map((path) => path.trim()));
      }
      if (out.kind === "readability") {
        out.minChars = Math.trunc(Number(out.minChars ?? 0)) || 0;
        out.minParagraphs = Math.trunc(Number(out.minParagraphs ?? 2)) || 0;
        out.maxLinkDensity = Math.trunc(Number(out.maxLinkDensity ?? 55)) || 0;
      }
      if (out.kind === "source") {
        out.sourceTypes = distinct(
          (out.sourceTypes ?? []).map((type) => type.trim().toLowerCase()),
        );
      }
      if (out.kind === "category") {
        out.categoryKind = (out.categoryKind ?? "durability").trim().toLowerCase();
        out.categoryLabels = distinct(
          (out.categoryLabels ?? []).map((label) => label.trim().toLowerCase()),
        );
      }
      if (out.kind === "visits") {
        out.visits = Math.trunc(Number(out.visits ?? 0)) || 0;
      }
      if (out.kind === "age") {
        out.ageDays = Math.trunc(Number(out.ageDays ?? 0)) || 0;
        out.ageSince = out.ageSince === "first_capture" ? "first_capture" : "last_capture";
      }
      if (out.kind === "defer") {
        out.deferDays = Math.trunc(Number(out.deferDays ?? 0)) || 0;
      }
      if (out.kind === "settle") {
        out.settleTo = out.settleTo === "stub" ? "stub" : "semantic";
      }
      if (out.kind === "model") {
        const prompt = cleanOptional(out.prompt);
        if (prompt) out.prompt = prompt;
        else delete out.prompt;
        const model = cleanOptional(out.model);
        if (model) out.model = model;
        else delete out.model;
        out.input ??= "gist";
      }
      return out;
    }),
    edges: policy.edges.map((edge) => ({
      id: edge.id,
      source: edge.source,
      target: edge.target,
      ...(edge.sourceHandle ? { sourceHandle: edge.sourceHandle } : {}),
    })),
  };
}

/**
 * A comparison form of a policy, insensitive to how completely each side
 * spells out default field values. The server serialises every `Node` field
 * (zeros, empty lists, nulls); the editor's graphs carry only what was set.
 * Both project to the same sparse shape here — list and optional fields only
 * when present, kind-specific scalars only when non-zero, `ageSince`/`input`
 * only on the kinds they belong to — with nodes and edges sorted by id.
 * Used to tell "the saved graph is the automatic default" from "the user
 * saved their own rules" without an API flag for it.
 */
export function canonicalPolicy(policy: Policy): string {
  const normalized = normalisePolicy(policy);
  const nodes = normalized.nodes
    .map((node) => {
      const out: Record<string, unknown> = {
        id: node.id,
        kind: node.kind,
        x: node.position.x,
        y: node.position.y,
      };
      if (node.label) out.label = node.label;
      if (node.domains?.length) out.domains = node.domains;
      if (node.paths?.length) out.paths = node.paths;
      if (node.sourceTypes?.length) out.sourceTypes = node.sourceTypes;
      // The server serialises categoryKind ("durability") on every node, so
      // it only counts on category nodes, like the readability scalars.
      if (node.kind === "category") {
        out.categoryKind = (node.categoryKind ?? "durability").trim().toLowerCase();
        if (node.categoryLabels?.length) out.categoryLabels = node.categoryLabels;
      }
      if (node.visits) out.visits = node.visits;
      if (node.ageDays) out.ageDays = node.ageDays;
      if (node.kind === "age") out.ageSince = node.ageSince ?? "last_capture";
      if (node.deferDays) out.deferDays = node.deferDays;
      if (node.kind === "settle" && node.settleTo === "stub") out.settleTo = "stub";
      // The server serialises readability scalars (2/55) on every node, so they
      // only count on readability nodes; elsewhere they would make even the
      // untouched default look custom.
      if (node.kind === "readability") {
        if (node.minChars) out.minChars = node.minChars;
        if (node.minParagraphs) out.minParagraphs = node.minParagraphs;
        if (node.maxLinkDensity) out.maxLinkDensity = node.maxLinkDensity;
      }
      if (node.kind === "model") {
        out.input = node.input ?? "gist";
        if (node.prompt) out.prompt = node.prompt;
        if (node.model) out.model = node.model;
      }
      return out;
    })
    .sort((a, b) => String(a.id).localeCompare(String(b.id)));
  const edges = normalized.edges
    .map((edge) => ({
      id: edge.id,
      source: edge.source,
      target: edge.target,
      sourceHandle: edge.sourceHandle ?? "",
    }))
    .sort((a, b) => a.id.localeCompare(b.id));
  return JSON.stringify({ nodes, edges });
}

function cleanOptional(value: string | undefined): string | undefined {
  const trimmed = String(value ?? "").trim();
  return trimmed ? trimmed : undefined;
}

// `crypto.randomUUID` needs a secure context; the app may be served over plain
// HTTP on a LAN address, where `getRandomValues` is still available.
function randomId(): string {
  const bytes = new Uint8Array(4);
  crypto.getRandomValues(bytes);
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

function cleanList(values: string[]): string[] {
  return [...new Set(values.map((value) => String(value).trim()).filter(Boolean))];
}

/** Drops empties and duplicates after the caller normalises each value. */
function distinct(values: string[]): string[] {
  return [...new Set(values.filter(Boolean))];
}

/** Every reason the server would reject this graph. Empty means ready. */
export function validatePolicy(policy: Policy): string[] {
  const errors: string[] = [];
  if (policy.version !== POLICY_VERSION) {
    errors.push(`Unsupported policy version ${policy.version}.`);
  }
  if (!policy.nodes.length) {
    errors.push("The policy needs an entry node.");
    return errors;
  }
  if (policy.nodes.length > MAX_NODES) {
    errors.push(`A policy may have at most ${MAX_NODES} nodes.`);
  }

  const ids = new Set<string>();
  let entries = 0;
  for (const node of policy.nodes) {
    const id = node.id.trim();
    if (!id) errors.push("Every node needs an id.");
    if (id !== node.id) errors.push(`Node id “${node.id}” has leading or trailing whitespace.`);
    if ([...id].length > 64) errors.push(`Node id “${id}” is too long.`);
    if (ids.has(id)) errors.push(`Duplicate node id “${id}”.`);
    ids.add(id);
    if (!POLICY_KINDS.includes(node.kind)) {
      errors.push(`Node “${id || node.id}” has unknown kind “${String(node.kind)}”.`);
    }
    if (node.kind === "entry") entries += 1;
    if (node.kind === "domain") {
      const domains = (node.domains ?? []).filter((domain) => domain.trim());
      if (!domains.length) errors.push(`“${nodeLabel(node)}” needs at least one domain.`);
      if (domains.length > 100) errors.push(`“${nodeLabel(node)}” may match at most 100 domains.`);
    }
    if (node.kind === "url") {
      const paths = (node.paths ?? []).filter((path) => path.trim());
      if (!paths.length) errors.push(`“${nodeLabel(node)}” needs at least one URL part.`);
      if (paths.length > MAX_URL_PATHS) {
        errors.push(`“${nodeLabel(node)}” may match at most ${MAX_URL_PATHS} URL parts.`);
      }
    }
    if (node.kind === "readability") {
      const minChars = Math.trunc(Number(node.minChars ?? 0));
      if (!(minChars >= 0 && minChars <= MAX_READABILITY_CHARS)) {
        errors.push(
          `“${nodeLabel(node)}” needs a minimum character count between 0 and ${MAX_READABILITY_CHARS}.`,
        );
      }
      const minParagraphs = Math.trunc(Number(node.minParagraphs ?? 2));
      if (!(minParagraphs >= 0 && minParagraphs <= MAX_READABILITY_PARAGRAPHS)) {
        errors.push(
          `“${nodeLabel(node)}” needs a minimum paragraph count between 0 and ${MAX_READABILITY_PARAGRAPHS}.`,
        );
      }
      const maxLinkDensity = Math.trunc(Number(node.maxLinkDensity ?? 55));
      if (!(maxLinkDensity >= 0 && maxLinkDensity <= 100)) {
        errors.push(`“${nodeLabel(node)}” needs a maximum link density between 0 and 100 percent.`);
      }
    }
    if (node.kind === "source" && !(node.sourceTypes ?? []).some((type) => type.trim())) {
      errors.push(`“${nodeLabel(node)}” needs at least one source type.`);
    }
    if (node.kind === "category") {
      const kind = (node.categoryKind ?? "").trim().toLowerCase();
      if (!categoryKindDef(kind)) {
        errors.push(`“${nodeLabel(node)}” needs a category kind of topic, durability or language.`);
      }
      const labels = (node.categoryLabels ?? []).filter((label) => label.trim());
      if (!labels.length) {
        errors.push(`“${nodeLabel(node)}” needs at least one category label.`);
      }
      if (labels.length > MAX_CATEGORY_LABELS) {
        errors.push(
          `“${nodeLabel(node)}” may match at most ${MAX_CATEGORY_LABELS} category labels.`,
        );
      }
      if (
        labels.some(
          (label) =>
            [...label.trim()].length > MAX_CATEGORY_LABEL_CHARS ||
            !/^[a-z0-9_-]+$/i.test(label.trim()),
        )
      ) {
        errors.push(
          `“${nodeLabel(node)}” category labels must be lowercase letters, digits, '-' and '_'.`,
        );
      }
    }
    if (node.kind === "visits") {
      const threshold = Math.trunc(Number(node.visits ?? 0));
      if (!(threshold >= 1 && threshold <= MAX_VISITS)) {
        errors.push(`“${nodeLabel(node)}” needs a visit count between 1 and ${MAX_VISITS}.`);
      }
    }
    if (node.kind === "age") {
      const threshold = Math.trunc(Number(node.ageDays ?? 0));
      if (!(threshold >= 1 && threshold <= MAX_AGE_DAYS)) {
        errors.push(`“${nodeLabel(node)}” needs an age between 1 and ${MAX_AGE_DAYS} days.`);
      }
      if (node.ageSince !== undefined && !AGE_BASES.includes(node.ageSince)) {
        errors.push(`“${nodeLabel(node)}” must measure age from the first or last capture.`);
      }
    }
    if (node.kind === "defer") {
      const days = Math.trunc(Number(node.deferDays ?? 0));
      if (!(days >= 1 && days <= MAX_DEFER_DAYS)) {
        errors.push(`“${nodeLabel(node)}” needs a delay between 1 and ${MAX_DEFER_DAYS} days.`);
      }
    }
    if (node.kind === "settle") {
      if (node.settleTo !== undefined && node.settleTo !== "semantic" && node.settleTo !== "stub") {
        errors.push(`“${nodeLabel(node)}” must settle at semantic or stub.`);
      }
    }
    if (node.kind === "model") {
      if (node.input !== undefined && !MODEL_INPUTS.includes(node.input)) {
        errors.push(`“${nodeLabel(node)}” must use metadata, gist or excerpt input.`);
      }
      if ([...(node.prompt ?? "")].length > MAX_PROMPT_CHARS) {
        errors.push(`“${nodeLabel(node)}” prompt is longer than ${MAX_PROMPT_CHARS} characters.`);
      }
      if ([...(node.model ?? "")].length > MAX_MODEL_CHARS) {
        errors.push(`“${nodeLabel(node)}” model id is longer than ${MAX_MODEL_CHARS} characters.`);
      }
    }
  }
  if (entries !== 1) {
    errors.push(`A policy needs exactly one entry node; found ${entries}.`);
  }

  const byId = new Map(policy.nodes.map((node) => [node.id, node]));
  const wired = new Set<string>();
  for (const edge of policy.edges) {
    const source = byId.get(edge.source);
    if (!source) {
      errors.push(`Edge “${edge.id}” starts at an unknown node.`);
      continue;
    }
    if (!byId.has(edge.target)) {
      errors.push(`Edge “${edge.id}” ends at an unknown node.`);
      continue;
    }
    if (edge.source === edge.target) errors.push(`Edge “${edge.id}” loops onto its own node.`);
    const handle = edge.sourceHandle ?? "";
    if (!outputsFor(source).some((output) => output.id === handle)) {
      errors.push(`“${nodeLabel(source)}” has no output named “${handle}”.`);
    }
    const key = `${edge.source}\u0000${handle}`;
    if (wired.has(key)) {
      errors.push(`“${nodeLabel(source)}” output “${handle}” is connected more than once.`);
    }
    wired.add(key);
  }

  const entry = policy.nodes.find((node) => node.kind === "entry");
  if (entry) {
    const path = new Set<string>();
    const done = new Set<string>();
    walk(entry, byId, policy.edges, path, done, errors);
  }
  return errors;
}

function walk(
  node: PolicyNode,
  byId: Map<string, PolicyNode>,
  edges: PolicyEdge[],
  path: Set<string>,
  done: Set<string>,
  errors: string[],
): void {
  if (done.has(node.id)) return;
  if (path.has(node.id)) {
    errors.push(`The policy loops through “${nodeLabel(node)}”.`);
    return;
  }
  path.add(node.id);
  for (const output of outputsFor(node)) {
    const edge = edges.find(
      (candidate) => candidate.source === node.id && (candidate.sourceHandle ?? "") === output.id,
    );
    const next = edge ? byId.get(edge.target) : undefined;
    if (!next) {
      errors.push(`“${nodeLabel(node)}” output “${output.label}” is not connected.`);
      continue;
    }
    walk(next, byId, edges, path, done, errors);
  }
  path.delete(node.id);
  done.add(node.id);
}

export interface PolicyNodeData extends Record<string, unknown> {
  node: PolicyNode;
}

export type FlowNode = Node<PolicyNodeData>;

export function flowFromPolicy(policy: Policy): { nodes: FlowNode[]; edges: Edge[] } {
  const byId = new Map(policy.nodes.map((node) => [node.id, node]));
  return {
    nodes: policy.nodes.map((node) => ({
      id: node.id,
      type: "policy",
      position: { ...node.position },
      ariaLabel: nodeLabel(node),
      data: { node: structuredClone(node) },
    })),
    edges: policy.edges.map((edge) => flowEdgeFor(edge, byId.get(edge.source))),
  };
}

export function flowEdgeFor(edge: PolicyEdge, source?: PolicyNode): Edge {
  const handle = edge.sourceHandle ?? "";
  return {
    id: edge.id,
    source: edge.source,
    target: edge.target,
    sourceHandle: handle || null,
    label: source ? handleLabel(source, handle) : handle || undefined,
    labelStyle: "fill:var(--mem2-muted);font-size:10px;font-weight:600",
    style: edgeStyle(handle),
    // `MarkerType.ArrowClosed`; the literal avoids a runtime import.
    markerEnd: { type: "arrowclosed", width: 14, height: 14 },
  };
}

// Colours are theme tokens, not hexes: the pastel dark-mode values would
// vanish on the light canvas, while the tokens carry a light variant.
function edgeStyle(handle: string): string {
  if (handle === MATCH || handle === KEEP) return "stroke:var(--mem2-ok)";
  if (handle === ELSE || handle === DEMOTE) return "stroke:var(--mem2-warn)";
  if (handle === UNSURE) return "stroke:#8b5cf6";
  return "stroke:var(--mem2-accent)";
}

export function policyFromFlow(nodes: FlowNode[], edges: Edge[]): Policy {
  return {
    version: POLICY_VERSION,
    nodes: nodes.map((node) => ({
      ...structuredClone(node.data.node),
      position: { x: node.position.x, y: node.position.y },
    })),
    edges: edges.map((edge) => ({
      id: edge.id,
      source: edge.source,
      target: edge.target,
      ...(edge.sourceHandle ? { sourceHandle: edge.sourceHandle } : {}),
    })),
  };
}
