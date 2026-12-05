// Presentation helpers shared by the pipeline editor and its custom nodes.
//
// This module is imported only by the options page. The service worker imports
// `pipeline.ts`, not this file, so the SvelteFlow dependency never reaches the
// MV3 bundle.

import type { Edge, Node } from "@xyflow/svelte";
import type { Pipeline, PipelineEdge, PipelineNode, PipelineNodeKind } from "./types";

export interface PipelineNodeData extends Record<string, unknown> {
  node: PipelineNode;
}

export type FlowNode = Node<PipelineNodeData>;

export const NODE_KINDS: PipelineNodeKind[] = [
  "url",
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
    { id: "fail", label: "Registry" },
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

export function outputsFor(kind: PipelineNodeKind): OutputHandle[] {
  return OUTPUTS[kind] || [];
}

export function hasOutputs(kind: PipelineNodeKind): boolean {
  return outputsFor(kind).length > 0;
}

export function kindLabel(kind: PipelineNodeKind): string {
  switch (kind) {
    case "entry":
      return "Page loaded";
    case "url":
      return "URL rule";
    case "registry":
      return "Site registry";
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

/** A short line under the node title so the graph is readable when zoomed out. */
export function nodeSummary(node: PipelineNode): string {
  switch (node.kind) {
    case "entry":
      return "when a page finishes loading";
    case "url": {
      const count = node.patterns?.length || 0;
      if (!count) return node.action === "allow" ? "empty allowlist" : "no patterns";
      return `${node.action === "allow" ? "match" : "block"} · ${count} pattern${
        count === 1 ? "" : "s"
      }`;
    }
    case "registry": {
      const count = node.allowPatterns?.length || 0;
      return count ? `${count} override${count === 1 ? "" : "s"}` : "no overrides";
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
  return {
    nodes: pipeline.nodes.map((node) => ({
      id: node.id,
      type: "pipeline",
      position: { ...node.position },
      data: { node: { ...node } },
    })),
    edges: pipeline.edges.map((edge) => flowEdge(edge)),
  };
}

function flowEdge(edge: PipelineEdge): Edge {
  return {
    id: edge.id,
    source: edge.source,
    target: edge.target,
    sourceHandle: edge.sourceHandle || null,
    label: edge.sourceHandle || undefined,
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
  if (kind === "registry") node.allowPatterns = [];
  if (kind === "min-chars" || kind === "quality") node.minChars = 500;
  if (kind === "skip") node.reason = "";
  return node;
}

/** Trims pattern lists and drops blank lines before validation or saving. */
export function normalisePipeline(pipeline: Pipeline): Pipeline {
  return {
    ...pipeline,
    nodes: pipeline.nodes.map((node) => {
      if (node.kind === "url") {
        return { ...node, patterns: cleanList(node.patterns) };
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
