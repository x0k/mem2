// The consolidation policy graph: the server-side mirror of the editor.
//
// The server validates the stored graph, but the editor runs the same rules so
// Save can be disabled and the user sees what is missing before a round trip.

// Types only: this module is imported by unit tests and by the server-side
// validation mirror, so it must not pull the SvelteFlow runtime into Node.
import type { Edge, Node } from "@xyflow/svelte";

import { m } from "#lib/paraglide/messages.js";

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

/** The fields every node carries, whatever its kind. Mirrors `NodeBase` in
 * `server/src/policy.rs`; each variant below carries only its own fields,
 * matching the server's tagged-union serialisation. */
export interface PolicyNodeBase {
  id: string;
  position: PolicyPosition;
  label?: string;
}

export interface EntryPolicyNode extends PolicyNodeBase {
  kind: "entry";
}

/** `domain` nodes: hostnames, matched on the domain and its subdomains. */
export interface DomainPolicyNode extends PolicyNodeBase {
  kind: "domain";
  domains: string[];
}

/** `url` nodes: substrings matched against the URL past the host. */
export interface UrlPolicyNode extends PolicyNodeBase {
  kind: "url";
  paths: string[];
}

/** `readability` nodes: minimum reported characters for the match branch. */
export interface ReadabilityPolicyNode extends PolicyNodeBase {
  kind: "readability";
  minChars: number;
  /** Minimum reported paragraphs for the match branch. */
  minParagraphs: number;
  /** Maximum link density (percent) for the match branch. */
  maxLinkDensity: number;
}

/** `source` nodes: capture source types. */
export interface SourcePolicyNode extends PolicyNodeBase {
  kind: "source";
  sourceTypes: string[];
}

/** `category` nodes: which fixed question to branch on, and the labels of
 * that kind that take the match branch. */
export interface CategoryPolicyNode extends PolicyNodeBase {
  kind: "category";
  categoryKind: string;
  categoryLabels: string[];
}

/** `visits` nodes: minimum encounter count for the matching branch. */
export interface VisitsPolicyNode extends PolicyNodeBase {
  kind: "visits";
  visits: number;
}

/** `age` nodes: minimum whole days since the chosen capture, and which
 * capture it counts from. */
export interface AgePolicyNode extends PolicyNodeBase {
  kind: "age";
  ageDays: number;
  ageSince: AgeBasis;
}

/** `model` nodes: how much of the document the question carries, plus
 * optional extra guidance and model id. */
export interface ModelPolicyNode extends PolicyNodeBase {
  kind: "model";
  input: ModelInput;
  prompt?: string;
  model?: string;
}

/** `settle` nodes: which tier to settle at. */
export interface SettlePolicyNode extends PolicyNodeBase {
  kind: "settle";
  settleTo: SettleTo;
}

export interface RemovePolicyNode extends PolicyNodeBase {
  kind: "remove";
}

/** `defer` nodes: days to keep the text before the graph runs again. */
export interface DeferPolicyNode extends PolicyNodeBase {
  kind: "defer";
  deferDays: number;
}

export type PolicyNode =
  | EntryPolicyNode
  | DomainPolicyNode
  | UrlPolicyNode
  | ReadabilityPolicyNode
  | SourcePolicyNode
  | CategoryPolicyNode
  | VisitsPolicyNode
  | AgePolicyNode
  | ModelPolicyNode
  | SettlePolicyNode
  | RemovePolicyNode
  | DeferPolicyNode;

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

// Labels are evaluated at import time: the web app reloads on a locale switch
// (and Node unit tests resolve to the base locale), so they are always in the
// active language where this module runs.
export const CATEGORY_KINDS: CategoryKindDef[] = [
  {
    kind: "topic",
    label: m.policy_category_topic(),
    variants: ["technology", "science", "health", "money", "culture", "other"],
  },
  {
    kind: "durability",
    label: m.policy_category_durability(),
    variants: ["evergreen", "ephemeral"],
  },
  {
    kind: "language",
    label: m.policy_category_language(),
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
    label: m.policy_group_checks(),
    kinds: ["domain", "url", "source", "category", "readability", "visits", "age"],
  },
  { label: m.policy_group_judgement(), kinds: ["model"] },
  { label: m.policy_group_outcomes(), kinds: ["settle", "defer", "remove"] },
];

export interface OutputHandle {
  id: string;
  label: string;
}

// Built per call so handle/edge labels resolve in the active locale at
// graph-build time rather than freezing at import time.
function outputDefs(kind: PolicyNodeKind): OutputHandle[] {
  switch (kind) {
    case "entry":
      return [{ id: ENTRY_OUT, label: m.policy_output_start_review() }];
    case "domain":
    case "url":
    case "source":
    case "category":
      return [
        { id: MATCH, label: m.policy_output_matches() },
        { id: ELSE, label: m.policy_output_otherwise() },
      ];
    case "readability":
      return [
        { id: MATCH, label: m.policy_output_readable() },
        { id: ELSE, label: m.policy_output_not_readable() },
      ];
    case "visits":
      return [
        { id: MATCH, label: m.policy_output_at_least() },
        { id: ELSE, label: m.policy_output_fewer() },
      ];
    case "age":
      return [
        { id: MATCH, label: m.policy_output_older() },
        { id: ELSE, label: m.policy_output_newer() },
      ];
    case "model":
      return [
        { id: KEEP, label: m.policy_output_keep_text() },
        { id: DEMOTE, label: m.policy_output_demote() },
        { id: UNSURE, label: m.policy_output_unsure() },
      ];
    default:
      return [];
  }
}

export function outputsFor(node: PolicyNode): OutputHandle[] {
  return outputDefs(node.kind);
}

export function handleLabel(node: PolicyNode, handle: string): string {
  return outputsFor(node).find((output) => output.id === handle)?.label ?? handle;
}

export function kindLabel(kind: PolicyNodeKind): string {
  switch (kind) {
    case "entry":
      return m.policy_kind_entry();
    case "domain":
      return m.search_domain_label();
    case "url":
      return m.policy_kind_url();
    case "source":
      return m.policy_kind_source();
    case "category":
      return m.policy_kind_category();
    case "readability":
      return m.policy_kind_readability();
    case "visits":
      return m.policy_kind_visits();
    case "age":
      return m.policy_kind_age();
    case "model":
      return m.policy_kind_model();
    case "settle":
      return m.policy_kind_settle();
    case "remove":
      return m.policy_kind_remove();
    case "defer":
      return m.policy_kind_defer();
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
      return m.policy_summary_entry();
    case "domain": {
      const domains = cleanList(node.domains ?? []).map((domain) =>
        domain.replace(/^\./, "").toLowerCase(),
      );
      if (!domains.length) return m.policy_summary_no_domains();
      if (domains.length === 1) return domains[0];
      return `${domains[0]} +${domains.length - 1}`;
    }
    case "url": {
      const paths = cleanList(node.paths ?? []);
      if (!paths.length) return m.policy_summary_no_url_parts();
      if (paths.length === 1) return paths[0];
      return `${paths[0]} +${paths.length - 1}`;
    }
    case "source": {
      const types = cleanList(node.sourceTypes ?? []);
      return types.length ? types.join(", ") : m.policy_summary_no_source_types();
    }
    case "category": {
      const labels = cleanList(node.categoryLabels ?? []);
      const kind = (node.categoryKind ?? "durability").trim().toLowerCase();
      if (!labels.length) return m.policy_summary_no_category_labels({ kind });
      return `${kind}: ${labels[0]}${labels.length > 1 ? ` +${labels.length - 1}` : ""}`;
    }
    case "readability": {
      const paragraphs = Math.trunc(Number(node.minParagraphs ?? 2));
      const density = Math.trunc(Number(node.maxLinkDensity ?? 55));
      const chars = Math.trunc(Number(node.minChars ?? 0));
      return chars > 0
        ? m.policy_summary_readability_chars({ paragraphs, density, chars })
        : m.policy_summary_readability({ paragraphs, density });
    }
    case "visits": {
      const threshold = Math.trunc(Number(node.visits ?? 0));
      return threshold > 0
        ? m.policy_summary_visits({ count: threshold })
        : m.policy_summary_no_threshold();
    }
    case "age": {
      const threshold = Math.trunc(Number(node.ageDays ?? 0));
      const since =
        node.ageSince === "first_capture"
          ? m.policy_summary_first_capture()
          : m.policy_summary_last_capture();
      return threshold > 0
        ? m.policy_summary_age({ count: threshold, since })
        : m.policy_summary_no_age();
    }
    case "model": {
      const input = inputLabel(node.input);
      return node.prompt ? m.policy_summary_model_custom({ input }) : input;
    }
    case "settle":
      return node.settleTo === "stub"
        ? m.policy_summary_settle_stub()
        : m.policy_summary_settle_semantic();
    case "remove":
      return m.policy_summary_remove();
    case "defer": {
      const days = Math.trunc(Number(node.deferDays ?? 0));
      if (days <= 0) return m.policy_summary_no_delay();
      if (days >= MAX_DEFER_DAYS) return m.policy_summary_hold_text();
      return m.policy_summary_defer({ count: days });
    }
  }
}

export function inputLabel(input: ModelInput | undefined): string {
  switch (input) {
    case "excerpt":
      return m.policy_input_excerpt();
    case "gist":
      return m.policy_input_gist();
    default:
      return m.policy_input_metadata();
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

// One factory per kind, keyed by the same discriminant the server tags on.
// The mapped type keeps each factory honest about its variant's fields, and
// the indexed call in `newNode` needs no cast at all.
const NODE_FACTORIES: {
  [K in PolicyNodeKind]: (id: string, position: PolicyPosition) => Extract<PolicyNode, { kind: K }>;
} = {
  entry: (id, position) => ({ id, kind: "entry", position }),
  domain: (id, position) => ({ id, kind: "domain", position, domains: [] }),
  url: (id, position) => ({ id, kind: "url", position, paths: [] }),
  readability: (id, position) => ({
    id,
    kind: "readability",
    position,
    minChars: 0,
    minParagraphs: 2,
    maxLinkDensity: 55,
  }),
  source: (id, position) => ({ id, kind: "source", position, sourceTypes: [] }),
  category: (id, position) => ({
    id,
    kind: "category",
    position,
    categoryKind: "durability",
    categoryLabels: [],
  }),
  visits: (id, position) => ({ id, kind: "visits", position, visits: 2 }),
  age: (id, position) => ({
    id,
    kind: "age",
    position,
    ageDays: 7,
    ageSince: "last_capture",
  }),
  model: (id, position) => ({ id, kind: "model", position, input: "gist" }),
  settle: (id, position) => ({ id, kind: "settle", position, settleTo: "semantic" }),
  remove: (id, position) => ({ id, kind: "remove", position }),
  defer: (id, position) => ({ id, kind: "defer", position, deferDays: 7 }),
};

export function newNode<K extends PolicyNodeKind>(
  kind: K,
  position: PolicyPosition,
): Extract<PolicyNode, { kind: K }> {
  return NODE_FACTORIES[kind](`${kind}-${randomId()}`, position);
}

/** Per-kind normalisation, keyed by the same discriminant the factories
 * use. Each entry rebuilds its node with only that kind's fields parsed,
 * mirroring the server's `normalise` on the tagged union. */
const NODE_NORMALISERS: {
  [K in PolicyNodeKind]: (
    node: Extract<PolicyNode, { kind: K }>,
    common: PolicyNodeBase,
  ) => PolicyNode;
} = {
  entry: (_node, common) => ({ ...common, kind: "entry" }),
  domain: (node, common) => ({
    ...common,
    kind: "domain",
    domains: distinct(
      (node.domains ?? []).map((domain) =>
        domain.trim().replace(/^\.+/, "").replace(/\.+$/, "").toLowerCase(),
      ),
    ),
  }),
  url: (node, common) => ({
    ...common,
    kind: "url",
    paths: distinct((node.paths ?? []).map((path) => path.trim())),
  }),
  readability: (node, common) => ({
    ...common,
    kind: "readability",
    minChars: Math.trunc(Number(node.minChars ?? 0)) || 0,
    minParagraphs: Math.trunc(Number(node.minParagraphs ?? 2)) || 0,
    maxLinkDensity: Math.trunc(Number(node.maxLinkDensity ?? 55)) || 0,
  }),
  source: (node, common) => ({
    ...common,
    kind: "source",
    sourceTypes: distinct((node.sourceTypes ?? []).map((type) => type.trim().toLowerCase())),
  }),
  category: (node, common) => ({
    ...common,
    kind: "category",
    categoryKind: (node.categoryKind ?? "durability").trim().toLowerCase(),
    categoryLabels: distinct(
      (node.categoryLabels ?? []).map((label) => label.trim().toLowerCase()),
    ),
  }),
  visits: (node, common) => ({
    ...common,
    kind: "visits",
    visits: Math.trunc(Number(node.visits ?? 0)) || 0,
  }),
  age: (node, common) => ({
    ...common,
    kind: "age",
    ageDays: Math.trunc(Number(node.ageDays ?? 0)) || 0,
    ageSince: node.ageSince === "first_capture" ? "first_capture" : "last_capture",
  }),
  defer: (node, common) => ({
    ...common,
    kind: "defer",
    deferDays: Math.trunc(Number(node.deferDays ?? 0)) || 0,
  }),
  settle: (node, common) => ({
    ...common,
    kind: "settle",
    settleTo: node.settleTo === "stub" ? "stub" : "semantic",
  }),
  model: (node, common) => {
    const out: ModelPolicyNode = { ...common, kind: "model", input: node.input ?? "gist" };
    const prompt = cleanOptional(node.prompt);
    if (prompt) out.prompt = prompt;
    const model = cleanOptional(node.model);
    if (model) out.model = model;
    return out;
  },
  remove: (_node, common) => ({ ...common, kind: "remove" }),
};

function normaliseNode(node: PolicyNode): PolicyNode {
  const common: PolicyNodeBase = {
    id: node.id,
    position: { x: Number(node.position?.x) || 0, y: Number(node.position?.y) || 0 },
  };
  const label = cleanOptional(node.label);
  if (label) common.label = label;
  const normalise = NODE_NORMALISERS[node.kind];
  if (!normalise) {
    // A kind this build does not know (a newer server) has no normaliser;
    // pass it through untouched so validation can report it as unknown.
    return node;
  }
  return normalise(node as never, common);
}

/** Trimmed, de-duplicated form of the edited graph, ready to send. */
export function normalisePolicy(policy: Policy): Policy {
  return {
    version: POLICY_VERSION,
    nodes: policy.nodes.map(normaliseNode),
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
 * spells out default field values. A graph in the former flat format (every
 * field present on every node, zeros and nulls included) and the current
 * tagged-union form must call the same graph the same: both project to the
 * same sparse shape here — list and optional fields only when present,
 * kind-specific scalars only when non-zero, `ageSince`/`input` only on the
 * kinds they belong to — with nodes and edges sorted by id. Used to tell
 * "the saved graph is the automatic default" from "the user saved their own
 * rules" without an API flag for it.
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
      switch (node.kind) {
        case "domain":
          if (node.domains.length) out.domains = node.domains;
          break;
        case "url":
          if (node.paths.length) out.paths = node.paths;
          break;
        case "source":
          if (node.sourceTypes.length) out.sourceTypes = node.sourceTypes;
          break;
        case "category":
          out.categoryKind = (node.categoryKind ?? "durability").trim().toLowerCase();
          if (node.categoryLabels.length) out.categoryLabels = node.categoryLabels;
          break;
        case "visits":
          if (node.visits) out.visits = node.visits;
          break;
        case "age":
          if (node.ageDays) out.ageDays = node.ageDays;
          out.ageSince = node.ageSince ?? "last_capture";
          break;
        case "defer":
          if (node.deferDays) out.deferDays = node.deferDays;
          break;
        case "settle":
          if (node.settleTo === "stub") out.settleTo = "stub";
          break;
        case "readability":
          if (node.minChars) out.minChars = node.minChars;
          if (node.minParagraphs) out.minParagraphs = node.minParagraphs;
          if (node.maxLinkDensity) out.maxLinkDensity = node.maxLinkDensity;
          break;
        case "model":
          out.input = node.input ?? "gist";
          if (node.prompt) out.prompt = node.prompt;
          if (node.model) out.model = node.model;
          break;
        default:
          break;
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
    errors.push(m.policy_error_version({ version: policy.version }));
  }
  if (!policy.nodes.length) {
    errors.push(m.policy_error_needs_entry());
    return errors;
  }
  if (policy.nodes.length > MAX_NODES) {
    errors.push(m.policy_error_max_nodes({ max: MAX_NODES }));
  }

  const ids = new Set<string>();
  let entries = 0;
  for (const node of policy.nodes) {
    const id = node.id.trim();
    if (!id) errors.push(m.policy_error_id_required());
    if (id !== node.id) errors.push(m.policy_error_id_whitespace({ id: node.id }));
    if ([...id].length > 64) errors.push(m.policy_error_id_too_long({ id }));
    if (ids.has(id)) errors.push(m.policy_error_duplicate_id({ id }));
    ids.add(id);
    if (!POLICY_KINDS.includes(node.kind)) {
      errors.push(m.policy_error_unknown_kind({ id: id || node.id, kind: String(node.kind) }));
    }
    if (node.kind === "entry") entries += 1;
    if (node.kind === "domain") {
      const domains = (node.domains ?? []).filter((domain) => domain.trim());
      if (!domains.length) errors.push(m.policy_error_domain_required({ label: nodeLabel(node) }));
      if (domains.length > 100) errors.push(m.policy_error_domain_max({ label: nodeLabel(node) }));
    }
    if (node.kind === "url") {
      const paths = (node.paths ?? []).filter((path) => path.trim());
      if (!paths.length) errors.push(m.policy_error_url_required({ label: nodeLabel(node) }));
      if (paths.length > MAX_URL_PATHS) {
        errors.push(m.policy_error_url_max({ label: nodeLabel(node), max: MAX_URL_PATHS }));
      }
    }
    if (node.kind === "readability") {
      const minChars = Math.trunc(Number(node.minChars ?? 0));
      if (!(minChars >= 0 && minChars <= MAX_READABILITY_CHARS)) {
        errors.push(
          m.policy_error_min_chars_range({
            label: nodeLabel(node),
            max: MAX_READABILITY_CHARS,
          }),
        );
      }
      const minParagraphs = Math.trunc(Number(node.minParagraphs ?? 2));
      if (!(minParagraphs >= 0 && minParagraphs <= MAX_READABILITY_PARAGRAPHS)) {
        errors.push(
          m.policy_error_min_paragraphs_range({
            label: nodeLabel(node),
            max: MAX_READABILITY_PARAGRAPHS,
          }),
        );
      }
      const maxLinkDensity = Math.trunc(Number(node.maxLinkDensity ?? 55));
      if (!(maxLinkDensity >= 0 && maxLinkDensity <= 100)) {
        errors.push(m.policy_error_link_density_range({ label: nodeLabel(node) }));
      }
    }
    if (node.kind === "source" && !(node.sourceTypes ?? []).some((type) => type.trim())) {
      errors.push(m.policy_error_source_required({ label: nodeLabel(node) }));
    }
    if (node.kind === "category") {
      const kind = (node.categoryKind ?? "").trim().toLowerCase();
      if (!categoryKindDef(kind)) {
        errors.push(m.policy_error_category_kind({ label: nodeLabel(node) }));
      }
      const labels = (node.categoryLabels ?? []).filter((label) => label.trim());
      if (!labels.length) {
        errors.push(m.policy_error_category_label_required({ label: nodeLabel(node) }));
      }
      if (labels.length > MAX_CATEGORY_LABELS) {
        errors.push(
          m.policy_error_category_labels_max({
            label: nodeLabel(node),
            max: MAX_CATEGORY_LABELS,
          }),
        );
      }
      if (
        labels.some(
          (label) =>
            [...label.trim()].length > MAX_CATEGORY_LABEL_CHARS ||
            !/^[a-z0-9_-]+$/i.test(label.trim()),
        )
      ) {
        errors.push(m.policy_error_category_labels_format({ label: nodeLabel(node) }));
      }
    }
    if (node.kind === "visits") {
      const threshold = Math.trunc(Number(node.visits ?? 0));
      if (!(threshold >= 1 && threshold <= MAX_VISITS)) {
        errors.push(m.policy_error_visits_range({ label: nodeLabel(node), max: MAX_VISITS }));
      }
    }
    if (node.kind === "age") {
      const threshold = Math.trunc(Number(node.ageDays ?? 0));
      if (!(threshold >= 1 && threshold <= MAX_AGE_DAYS)) {
        errors.push(m.policy_error_age_range({ label: nodeLabel(node), max: MAX_AGE_DAYS }));
      }
      if (node.ageSince !== undefined && !AGE_BASES.includes(node.ageSince)) {
        errors.push(m.policy_error_age_since({ label: nodeLabel(node) }));
      }
    }
    if (node.kind === "defer") {
      const days = Math.trunc(Number(node.deferDays ?? 0));
      if (!(days >= 1 && days <= MAX_DEFER_DAYS)) {
        errors.push(m.policy_error_defer_range({ label: nodeLabel(node), max: MAX_DEFER_DAYS }));
      }
    }
    if (node.kind === "settle") {
      if (node.settleTo !== undefined && node.settleTo !== "semantic" && node.settleTo !== "stub") {
        errors.push(m.policy_error_settle_to({ label: nodeLabel(node) }));
      }
    }
    if (node.kind === "model") {
      if (node.input !== undefined && !MODEL_INPUTS.includes(node.input)) {
        errors.push(m.policy_error_model_input({ label: nodeLabel(node) }));
      }
      if ([...(node.prompt ?? "")].length > MAX_PROMPT_CHARS) {
        errors.push(m.policy_error_prompt_long({ label: nodeLabel(node), max: MAX_PROMPT_CHARS }));
      }
      if ([...(node.model ?? "")].length > MAX_MODEL_CHARS) {
        errors.push(m.policy_error_model_id_long({ label: nodeLabel(node), max: MAX_MODEL_CHARS }));
      }
    }
  }
  if (entries !== 1) {
    errors.push(m.policy_error_entries({ entries }));
  }

  const byId = new Map(policy.nodes.map((node) => [node.id, node]));
  const wired = new Set<string>();
  for (const edge of policy.edges) {
    const source = byId.get(edge.source);
    if (!source) {
      errors.push(m.policy_error_edge_unknown_source({ id: edge.id }));
      continue;
    }
    if (!byId.has(edge.target)) {
      errors.push(m.policy_error_edge_unknown_target({ id: edge.id }));
      continue;
    }
    if (edge.source === edge.target) errors.push(m.policy_error_edge_loop({ id: edge.id }));
    const handle = edge.sourceHandle ?? "";
    if (!outputsFor(source).some((output) => output.id === handle)) {
      errors.push(m.policy_error_no_output({ label: nodeLabel(source), handle }));
    }
    const key = `${edge.source}\u0000${handle}`;
    if (wired.has(key)) {
      errors.push(m.policy_error_output_connected_twice({ label: nodeLabel(source), handle }));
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
    errors.push(m.policy_error_policy_loop({ label: nodeLabel(node) }));
    return;
  }
  path.add(node.id);
  for (const output of outputsFor(node)) {
    const edge = edges.find(
      (candidate) => candidate.source === node.id && (candidate.sourceHandle ?? "") === output.id,
    );
    const next = edge ? byId.get(edge.target) : undefined;
    if (!next) {
      errors.push(
        m.policy_error_output_not_connected({
          label: nodeLabel(node),
          output: output.label,
        }),
      );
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
