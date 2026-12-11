// Presentation helpers shared by the pipeline editor and its custom nodes.
//
// This module is imported only by the options page. The service worker imports
// `pipeline.ts`, not this file, so the SvelteFlow dependency never reaches the
// MV3 bundle.

import { MarkerType, type Edge, type Node } from "@xyflow/svelte";

import { m } from "./paraglide/messages.js";
import {
  DEFAULT_MAX_LINK_DENSITY,
  DEFAULT_MIN_CHARS,
  DEFAULT_MIN_PARAGRAPHS,
  MAX_DECISION_PROMPT,
  isGlobalBlocklist,
} from "./settings";
import type { Pipeline, PipelineEdge, PipelineNode, PipelineNodeKind } from "./types";

export interface PipelineNodeData extends Record<string, unknown> {
  node: PipelineNode;
}

export type FlowNode = Node<PipelineNodeData>;

/**
 * The Add menu. The global list matchers and the terminals stay out of this
 * menu: they are pre-wired and edited in place.
 */
export interface NodeGroup {
  labelKey: "pipeline_group_checks" | "pipeline_group_outcomes";
  kinds: PipelineNodeKind[];
}

export const NODE_GROUPS: NodeGroup[] = [
  { labelKey: "pipeline_group_checks", kinds: ["url", "seen", "quality"] },
  { labelKey: "pipeline_group_outcomes", kinds: ["decision"] },
];

/** Resolves a group's label at call time so it follows the current locale. */
export function nodeGroupLabel(group: NodeGroup): string {
  return group.labelKey === "pipeline_group_checks"
    ? m.pipeline_group_checks()
    : m.pipeline_group_outcomes();
}

export interface OutputHandle {
  id: string;
  label: string;
}

type OutputLabelKey =
  | "pipeline_handle_start"
  | "pipeline_handle_matched"
  | "pipeline_handle_not_matched"
  | "pipeline_handle_new_encounter"
  | "pipeline_handle_same_visit"
  | "pipeline_handle_pass"
  | "pipeline_handle_low_quality"
  | "pipeline_handle_keep"
  | "pipeline_handle_skip"
  | "pipeline_handle_unsure";

// Handle ids are identifiers and stay as-is; only their displayed labels are
// localized, resolved in `outputsFor` at call time.
const OUTPUTS: Partial<Record<PipelineNodeKind, { id: string; labelKey: OutputLabelKey }[]>> = {
  entry: [{ id: "out", labelKey: "pipeline_handle_start" }],
  url: [
    { id: "match", labelKey: "pipeline_handle_matched" },
    { id: "else", labelKey: "pipeline_handle_not_matched" },
  ],
  seen: [
    { id: "pass", labelKey: "pipeline_handle_new_encounter" },
    { id: "fail", labelKey: "pipeline_handle_same_visit" },
  ],
  quality: [
    { id: "pass", labelKey: "pipeline_handle_pass" },
    { id: "fail", labelKey: "pipeline_handle_low_quality" },
  ],
  decision: [
    { id: "keep", labelKey: "pipeline_handle_keep" },
    { id: "skip", labelKey: "pipeline_handle_skip" },
    { id: "unsure", labelKey: "pipeline_handle_unsure" },
  ],
};

function outputLabel(key: OutputLabelKey): string {
  switch (key) {
    case "pipeline_handle_start":
      return m.pipeline_handle_start();
    case "pipeline_handle_matched":
      return m.pipeline_handle_matched();
    case "pipeline_handle_not_matched":
      return m.pipeline_handle_not_matched();
    case "pipeline_handle_new_encounter":
      return m.pipeline_handle_new_encounter();
    case "pipeline_handle_same_visit":
      return m.pipeline_handle_same_visit();
    case "pipeline_handle_pass":
      return m.pipeline_handle_pass();
    case "pipeline_handle_low_quality":
      return m.popup_low_quality();
    case "pipeline_handle_keep":
      return m.pipeline_handle_keep();
    case "pipeline_handle_skip":
      return m.pipeline_handle_skip();
    case "pipeline_handle_unsure":
      return m.pipeline_handle_unsure();
  }
}

export function outputsFor(node: PipelineNode): OutputHandle[] {
  return (OUTPUTS[node.kind] || []).map((output) => ({
    id: output.id,
    label: outputLabel(output.labelKey),
  }));
}

export function handleLabel(node: PipelineNode, handle: string): string {
  return outputsFor(node).find((output) => output.id === handle)?.label || handle;
}

export function kindLabel(kind: PipelineNodeKind): string {
  switch (kind) {
    case "entry":
      return m.pipeline_kind_entry();
    case "url":
      return m.pipeline_kind_url();
    case "seen":
      return m.pipeline_kind_seen();
    case "quality":
      return m.pipeline_kind_quality();
    case "decision":
      return m.pipeline_kind_decision();
    case "capture":
      return m.options_tab_capture();
    case "skip":
      return m.pipeline_kind_skip();
  }
}

export function nodeLabel(node: PipelineNode): string {
  return node.label || kindLabel(node.kind);
}

/** A short line under the node title so the graph is readable when zoomed out. */
export function nodeSummary(node: PipelineNode): string {
  switch (node.kind) {
    case "entry":
      return m.pipeline_summary_entry();
    case "url": {
      const count = node.patterns.length;
      if (isGlobalBlocklist(node)) {
        return count
          ? m.pipeline_summary_patterns_site_lists({ count })
          : m.pipeline_summary_site_lists_only();
      }
      return count ? m.pipeline_summary_patterns({ count }) : m.pipeline_summary_no_patterns();
    }
    case "seen":
      return m.pipeline_summary_seen();
    case "quality": {
      const parts: string[] = [];
      if (node.minChars > 0) parts.push(m.pipeline_summary_min_chars({ count: node.minChars }));
      if (node.minParagraphs > 0) {
        parts.push(m.pipeline_summary_min_paragraphs({ count: node.minParagraphs }));
      }
      if (node.maxLinkDensity < 1) {
        parts.push(
          m.pipeline_summary_max_links({ percent: Math.round(node.maxLinkDensity * 100) }),
        );
      }
      return parts.join(" · ") || m.pipeline_summary_all_checks_off();
    }
    case "decision":
      return node.prompt ? m.pipeline_summary_decision_custom() : m.pipeline_summary_decision();
    case "capture":
      return m.pipeline_summary_capture();
    case "skip":
      return node.reason || m.pipeline_summary_skip_default();
  }
}

export function flowFromPipeline(pipeline: Pipeline): {
  nodes: FlowNode[];
  edges: Edge[];
} {
  const byId = new Map(pipeline.nodes.map((node) => [node.id, node]));
  return {
    nodes: pipeline.nodes.map((node) => ({
      id: node.id,
      type: "pipeline",
      position: { ...node.position },
      data: { node: { ...node } },
    })),
    edges: pipeline.edges.map((edge) => flowEdgeFor(edge, byId.get(edge.source))),
  };
}

// Colours are theme tokens, not hexes: the pastel dark-mode values would
// vanish on the light canvas, while the tokens carry a light variant.
function edgeStyle(handle: string): string {
  if (handle === "else" || handle === "fail" || handle === "skip") return "stroke:var(--mem2-warn)";
  if (handle === "match" || handle === "keep" || handle === "pass") return "stroke:var(--mem2-ok)";
  if (handle === "unsure") return "stroke:#8b5cf6";
  return "stroke:var(--mem2-accent)";
}

/** Converts one stored edge to SvelteFlow, with a readable label and colour. */
export function flowEdgeFor(edge: PipelineEdge, source?: PipelineNode): Edge {
  const handle = edge.sourceHandle || "";
  return {
    id: edge.id,
    source: edge.source,
    target: edge.target,
    sourceHandle: handle || null,
    label: source ? handleLabel(source, handle) : handle || undefined,
    labelStyle: "fill:var(--mem2-muted);font-size:10px;font-weight:600",
    style: edgeStyle(handle),
    markerEnd: { type: MarkerType.ArrowClosed, width: 14, height: 14 },
  };
}

export function pipelineFromFlow(nodes: FlowNode[], edges: Edge[]): Pipeline {
  return {
    version: 1,
    nodes: nodes.map((node) => ({
      ...node.data.node,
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

/** A stable id that is safe to use in JSON and in SvelteFlow. */
export function newNodeId(kind: PipelineNodeKind): string {
  return `${kind}-${crypto.randomUUID().slice(0, 8)}`;
}

export function newNode(kind: PipelineNodeKind, position: { x: number; y: number }): PipelineNode {
  const base = { id: newNodeId(kind), position };
  switch (kind) {
    case "url":
      return { ...base, kind, patterns: [] };
    case "quality":
      return {
        ...base,
        kind,
        minChars: DEFAULT_MIN_CHARS,
        minParagraphs: DEFAULT_MIN_PARAGRAPHS,
        maxLinkDensity: DEFAULT_MAX_LINK_DENSITY,
      };
    case "skip":
      return { ...base, kind, reason: "" };
    default:
      return { ...base, kind };
  }
}

/** Trims pattern lists and skip reasons on save. */
export function normalisePipeline(pipeline: Pipeline): Pipeline {
  return {
    ...pipeline,
    nodes: pipeline.nodes.map((node) => {
      if (node.kind === "url") {
        return { ...node, patterns: cleanList(node.patterns) };
      }
      if (node.kind === "skip") {
        return { ...node, reason: String(node.reason || "").trim() };
      }
      if (node.kind === "decision") {
        const prompt = String(node.prompt || "")
          .trim()
          .slice(0, MAX_DECISION_PROMPT);
        if (!prompt) {
          const copy = { ...node };
          delete copy.prompt;
          return copy;
        }
        return { ...node, prompt };
      }
      return node;
    }),
  };
}

/**
 * Canonical comparison form for dirty detection, insensitive to node/edge
 * array order (each side is sorted by id). Positions are included (parity
 * with the web retention editor — dragging a node counts as a change).
 * Both sides of the comparison go through here: the saved settings'
 * pipeline and the editor's derived pipeline.
 */
export function canonicalPipeline(pipeline: Pipeline): string {
  const normalised = normalisePipeline(pipeline);
  const nodes = normalised.nodes
    .map((node) => {
      const out: Record<string, unknown> = {
        id: node.id,
        kind: node.kind,
        x: node.position.x,
        y: node.position.y,
      };
      if (node.label) out.label = node.label;
      if (node.kind === "url") out.patterns = node.patterns;
      if (node.kind === "quality") {
        out.minChars = node.minChars;
        out.minParagraphs = node.minParagraphs;
        out.maxLinkDensity = node.maxLinkDensity;
      }
      if (node.kind === "decision" && node.prompt) out.prompt = node.prompt;
      if (node.kind === "skip" && node.reason) out.reason = node.reason;
      return out;
    })
    .sort((a, b) => String(a.id).localeCompare(String(b.id)));
  const edges = normalised.edges
    .map((edge) => ({
      id: edge.id,
      source: edge.source,
      target: edge.target,
      sourceHandle: edge.sourceHandle ?? "",
    }))
    .sort((a, b) => a.id.localeCompare(b.id));
  return JSON.stringify({ nodes, edges });
}

function cleanList(value: string[]): string[] {
  return [...new Set(value.map((entry) => String(entry).trim()).filter(Boolean))];
}
