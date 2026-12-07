// Presentation helpers shared by the pipeline editor and its custom nodes.
//
// This module is imported only by the options page. The service worker imports
// `pipeline.ts`, not this file, so the SvelteFlow dependency never reaches the
// MV3 bundle.

import { MarkerType, type Edge, type Node } from "@xyflow/svelte";
import type {
  Pipeline,
  PipelineEdge,
  PipelineNode,
  PipelineNodeKind,
  SwitchCase,
} from "./types";

export interface PipelineNodeData extends Record<string, unknown> {
  node: PipelineNode;
}

export type FlowNode = Node<PipelineNodeData>;

export const NODE_KINDS: PipelineNodeKind[] = [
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
];

export interface OutputHandle {
  id: string;
  label: string;
}

const OUTPUTS: Partial<Record<PipelineNodeKind, OutputHandle[]>> = {
  entry: [{ id: "out", label: "Start" }],
  url: [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Fail" },
  ],
  registry: [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Listed" },
  ],
  youtube: [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Not a video" },
  ],
  seen: [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Seen" },
  ],
  "min-chars": [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Too short" },
  ],
  quality: [
    { id: "pass", label: "Pass" },
    { id: "fail", label: "Low quality" },
  ],
  decision: [
    { id: "keep", label: "Keep" },
    { id: "skip", label: "Skip" },
    { id: "unsure", label: "Unsure" },
  ],
};

export function outputsFor(node: PipelineNode): OutputHandle[] {
  if (node.kind === "switch") {
    return [
      ...(node.cases || []).map((entry, index) => ({
        id: `case-${entry.id}`,
        label: entry.label || `Case ${index + 1}`,
      })),
      { id: "default", label: "Other" },
    ];
  }
  return OUTPUTS[node.kind] || [];
}

export function handleLabel(node: PipelineNode, handle: string): string {
  return outputsFor(node).find((output) => output.id === handle)?.label || handle;
}

export function kindLabel(kind: PipelineNodeKind): string {
  switch (kind) {
    case "entry":
      return "Page loaded";
    case "url":
      return "URL rule";
    case "switch":
      return "Site switch";
    case "registry":
      return "Site list";
    case "youtube":
      return "YouTube video";
    case "seen":
      return "Recapture window";
    case "min-chars":
      return "Minimum characters";
    case "quality":
      return "Readability";
    case "decision":
      return "Decision model";
    case "capture":
      return "Capture";
    case "skip":
      return "Skip";
  }
}

export function nodeLabel(node: PipelineNode): string {
  return node.label || kindLabel(node.kind);
}

/** True when a node is syntactically valid but cannot change the outcome. */
export function nodeDoesNothing(node: PipelineNode): boolean {
  if (node.kind === "url") return !(node.patterns || []).length;
  if (node.kind === "min-chars") return !(node.minChars || 0);
  return false;
}

/** A short line under the node title so the graph is readable when zoomed out. */
export function nodeSummary(node: PipelineNode): string {
  switch (node.kind) {
    case "entry":
      return "when a page finishes loading";
    case "url": {
      const count = node.patterns?.length || 0;
      if (!count) {
        return node.action === "allow"
          ? "empty allowlist — does nothing"
          : "no patterns — does nothing";
      }
      return `${node.action === "allow" ? "match" : "block"} · ${count} pattern${
        count === 1 ? "" : "s"
      }`;
    }
    case "switch": {
      const cases = node.cases || [];
      if (!cases.length) return "everything goes to Other";
      const first = cases[0].label || "case 1";
      return cases.length === 1
        ? `${first} · rest to Other`
        : `${cases.length} routes · ${first} first`;
    }
    case "registry": {
      const count = node.allowPatterns?.length || 0;
      return count ? `${count} override${count === 1 ? "" : "s"}` : "uses your site lists";
    }
    case "youtube":
      return "video pages only";
    case "seen":
      return "skip recent captures";
    case "min-chars":
    case "quality": {
      const min = node.minChars || 0;
      return min > 0 ? `at least ${min} characters` : "length check off";
    }
    case "decision":
      return "ask the server";
    case "capture":
      return "save to mem2";
    case "skip":
      return node.reason || "stop here";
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

function edgeStyle(handle: string): string {
  if (handle === "fail" || handle === "skip") return "stroke:#fbbf24";
  if (handle === "keep" || handle === "pass") return "stroke:#4ade80";
  if (handle === "unsure") return "stroke:#c4b5fd";
  return "stroke:#60a5fa";
}

/** Converts one stored edge to SvelteFlow, with a readable label and colour. */
export function flowEdgeFor(
  edge: PipelineEdge,
  source?: PipelineNode,
): Edge {
  const handle = edge.sourceHandle || "";
  return {
    id: edge.id,
    source: edge.source,
    target: edge.target,
    sourceHandle: handle || null,
    label: source ? handleLabel(source, handle) : handle || undefined,
    labelStyle: "fill:#cbd5e1;font-size:10px;font-weight:600",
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

export function newNode(
  kind: PipelineNodeKind,
  position: { x: number; y: number },
): PipelineNode {
  const node: PipelineNode = { id: newNodeId(kind), kind, position };
  if (kind === "url") {
    node.action = "block";
    node.patterns = [];
  }
  if (kind === "switch") node.cases = [];
  if (kind === "registry") node.allowPatterns = [];
  if (kind === "min-chars" || kind === "quality") node.minChars = 500;
  if (kind === "skip") node.reason = "";
  return node;
}

/** Trims pattern lists and drops blank or rule-less switch cases on save. */
export function normalisePipeline(pipeline: Pipeline): Pipeline {
  return {
    ...pipeline,
    nodes: pipeline.nodes.map((node) => {
      if (node.kind === "url") {
        return { ...node, patterns: cleanList(node.patterns) };
      }
      if (node.kind === "switch") {
        return { ...node, cases: cleanCases(node.cases) };
      }
      if (node.kind === "registry") {
        return { ...node, allowPatterns: cleanList(node.allowPatterns) };
      }
      if (node.kind === "skip") {
        return { ...node, reason: String(node.reason || "").trim() };
      }
      return node;
    }),
  };
}

function cleanList(value: string[] | undefined): string[] {
  return [
    ...new Set(
      (value || []).map((entry) => String(entry).trim()).filter(Boolean),
    ),
  ];
}

function cleanCases(value: SwitchCase[] | undefined): SwitchCase[] {
  const seen = new Set<string>();
  const cases: SwitchCase[] = [];
  for (const entry of value || []) {
    const patterns = cleanList(entry.patterns);
    // A case with no patterns can never match; drop it instead of saving a
    // block that looks configured but does nothing.
    if (!patterns.length) continue;
    let id = String(entry.id || "").trim() || `case-${crypto.randomUUID().slice(0, 8)}`;
    while (seen.has(id)) id = `case-${crypto.randomUUID().slice(0, 8)}`;
    seen.add(id);
    const label = String(entry.label || "").trim().slice(0, 80);
    cases.push({ id, ...(label ? { label } : {}), patterns });
  }
  return cases;
}
