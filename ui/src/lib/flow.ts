// Shared SvelteFlow editor plumbing for the two graph editors (web
// consolidation policy, extension pipeline). The stateful helpers
// (selection, patching the selected node, connection validation,
// node appending) were byte-identical in both editors; the edge
// decoration differed only in which handles count as ok/warn. Domain
// modules keep their kind/outputs/labels logic and pass it in here.
// Type-only xyflow imports: this module must stay runtime-free of
// @xyflow/svelte so pure domain modules can import it in Node tests.

import type { Connection, Edge } from "@xyflow/svelte";

/** Trimmed, deduped, non-empty strings — the shared list-cleaning rule. */
export function cleanStringList(values: string[]): string[] {
  return [...new Set(values.map((value) => String(value).trim()).filter(Boolean))];
}

export interface FlowEdgeHandles {
  /** Handles coloured as "ok" (passes). */
  ok: readonly string[];
  /** Handles coloured as "warn" (diverted/rejected routes). */
  warn: readonly string[];
  /** The undecided handle, coloured violet when set. */
  unsure?: string;
}

function flowEdgeStyle(handle: string, handles: FlowEdgeHandles): string {
  if (handles.warn.includes(handle)) return "stroke:var(--mem2-warn)";
  if (handles.ok.includes(handle)) return "stroke:var(--mem2-ok)";
  if (handles.unsure && handle === handles.unsure) return "stroke:#8b5cf6";
  return "stroke:var(--mem2-accent)";
}

/**
 * Convert one stored edge to a SvelteFlow edge: themed label/colour and
 * an arrow marker. `label` is the domain-computed handle label; pass
 * `undefined` to fall back to the raw handle id.
 */
export function decorateFlowEdge(
  edge: { id: string; source: string; target: string; sourceHandle?: string | null },
  label: string | undefined,
  handles: FlowEdgeHandles,
): Edge {
  const handle = edge.sourceHandle ?? "";
  return {
    id: edge.id,
    source: edge.source,
    target: edge.target,
    sourceHandle: handle || null,
    label: label ?? (handle || undefined),
    labelStyle: "fill:var(--mem2-muted);font-size:10px;font-weight:600",
    style: flowEdgeStyle(handle, handles),
    // `MarkerType.ArrowClosed`; the literal avoids a runtime import.
    markerEnd: { type: "arrowclosed", width: 14, height: 14 },
  };
}

/**
 * The secondary kind caption shown under a node title: present only
 * when a custom label replaced the default kind label (and never on
 * the entry node, whose label is structural).
 */
export function flowNodeCaption<K extends string>(
  kind: K,
  label: string | null | undefined,
  kindLabel: (kind: K) => string,
): string | undefined {
  return kind !== "entry" && label && label !== kindLabel(kind) ? kindLabel(kind) : undefined;
}

/** The slice of a SvelteFlow node the editor helpers operate on. */
export interface FlowEditorNode<N> {
  id: string;
  selected?: boolean;
  position: { x: number; y: number };
  data: { node: N };
}

export interface FlowEditorDeps<N, F extends FlowEditorNode<N>> {
  getNodes(): F[];
  setNodes(nodes: F[]): void;
  getEdges(): Edge[];
  setEdges(edges: Edge[]): void;
  outputsFor(node: N): { id: string }[];
  flowEdgeFor(
    edge: { id: string; source: string; target: string; sourceHandle: string },
    source: N,
  ): Edge;
  isPinned(node: N): boolean;
}

/**
 * Selection / patch / connection / append operations over a bound
 * nodes+edges pair, parameterized by the domain's outputs, edge
 * decoration and pinned predicate. The accessors read the live arrays
 * on every call, so they can close over $bindable component vars.
 * A patch never changes the node's kind; the cast keeps the union member.
 */
export function createFlowEditor<N extends { kind: string }, F extends FlowEditorNode<N>>(
  deps: FlowEditorDeps<N, F>,
) {
  function selectedFlowNode(): F | null {
    return deps.getNodes().find((node) => node.selected) ?? null;
  }

  function selectNode(id: string | null): void {
    const nodes = deps.getNodes();
    deps.setNodes(
      nodes.map((node) =>
        Boolean(node.selected) === (node.id === id)
          ? node
          : ({ ...node, selected: node.id === id } as F),
      ),
    );
  }

  function updateNode(patch: Partial<N>): void {
    const selected = selectedFlowNode();
    if (!selected) return;
    const id = selected.id;
    const updated = { ...selected.data.node, ...patch } as N;
    deps.setNodes(
      deps
        .getNodes()
        .map((node) =>
          node.id === id ? ({ ...node, data: { ...node.data, node: updated } } as F) : node,
        ),
    );
  }

  function removeSelected(): void {
    const node = selectedFlowNode();
    if (!node || deps.isPinned(node.data.node)) return;
    deps.setNodes(deps.getNodes().filter((entry) => entry.id !== node.id));
    deps.setEdges(
      deps.getEdges().filter((edge) => edge.source !== node.id && edge.target !== node.id),
    );
  }

  function isValidConnection(connection: Connection | Edge): boolean {
    if (!connection.source || !connection.target) return false;
    if (connection.source === connection.target) return false;
    const nodes = deps.getNodes();
    const source = nodes.find((node) => node.id === connection.source);
    const target = nodes.find((node) => node.id === connection.target);
    if (!source || !target) return false;
    if (target.data.node.kind === "entry") return false;
    if (!connection.sourceHandle) return false;
    if (
      !deps.outputsFor(source.data.node).some((output) => output.id === connection.sourceHandle)
    ) {
      return false;
    }
    return !deps
      .getEdges()
      .some(
        (edge) =>
          edge.source === connection.source &&
          (edge.sourceHandle || "") === connection.sourceHandle,
      );
  }

  function beforeConnect(connection: Connection): Edge | null {
    if (!isValidConnection(connection)) return null;
    const { source, target, sourceHandle } = connection;
    if (!source || !target || !sourceHandle) return null;
    const sourceNode = deps.getNodes().find((node) => node.id === source);
    if (!sourceNode) return null;
    return deps.flowEdgeFor(
      { id: `${source}-${sourceHandle}-${target}`, source, target, sourceHandle },
      sourceNode.data.node,
    );
  }

  function addNode(makeNode: (position: { x: number; y: number }) => F, after?: () => void): void {
    const nodes = deps.getNodes();
    const selected = nodes.find((node) => node.selected);
    const base = selected?.position || nodes[nodes.length - 1]?.position || { x: 0, y: 120 };
    const node = makeNode({ x: base.x + 280, y: base.y + 140 });
    deps.setNodes([
      ...nodes.map((entry) => (entry.selected ? ({ ...entry, selected: false } as F) : entry)),
      node,
    ]);
    after?.();
  }

  return { selectNode, updateNode, removeSelected, isValidConnection, beforeConnect, addNode };
}
