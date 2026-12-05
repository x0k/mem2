<script lang="ts">
  import {
    Background,
    ConnectionMode,
    Controls,
    SvelteFlow,
    type Connection,
    type Edge,
  } from "@xyflow/svelte";
  import "@xyflow/svelte/style.css";
  import PipelineNode from "./PipelineNode.svelte";
  import { validatePipeline } from "./settings";
  import type { PipelineNode as PipelineNodeModel } from "./types";
  import {
    NODE_KINDS,
    kindLabel,
    newNode,
    nodeLabel,
    normalisePipeline,
    pipelineFromFlow,
    type FlowNode,
  } from "./pipeline-ui";

  // The parent owns the graph while it is being edited. SvelteFlow updates
  // `nodes` and `edges` directly (drag, connect, delete); the parent derives the
  // pipeline and validates it. Loading, importing or resetting replaces these
  // arrays, which is the only direction that crosses the component boundary.
  let {
    nodes = $bindable<FlowNode[]>([]),
    edges = $bindable<Edge[]>([]),
  }: { nodes: FlowNode[]; edges: Edge[] } = $props();

  let selectedId = $state<string | null>(null);
  let addKind = $state<string>("url");

  const nodeTypes = { pipeline: PipelineNode };

  const selected = $derived(
    nodes.find((node) => node.id === selectedId) || null,
  );
  const selectedNode = $derived(selected ? selected.data.node : null);
  const errors = $derived(
    validatePipeline(normalisePipeline(pipelineFromFlow(nodes, edges))),
  );

  function updateNode(patch: Partial<PipelineNodeModel>): void {
    if (!selectedId) return;
    nodes = nodes.map((node) =>
      node.id === selectedId
        ? { ...node, data: { node: { ...node.data.node, ...patch } } }
        : node,
    );
  }

  function updatePatterns(field: "patterns" | "allowPatterns", value: string): void {
    updateNode({
      [field]: value.split(/\r?\n/).map((line) => line.trim()),
    } as Partial<PipelineNodeModel>);
  }

  function addNode(): void {
    const kind = addKind as PipelineNodeModel["kind"];
    const base = selected ? selected.position : nodes[0]?.position || { x: 0, y: 0 };
    const node = newNode(kind, { x: base.x + 240, y: base.y + 120 });
    nodes = [...nodes, {
      id: node.id,
      type: "pipeline",
      position: node.position,
      data: { node },
    }];
    selectedId = node.id;
  }

  function removeSelected(): void {
    if (!selectedId || selectedNode?.kind === "entry") return;
    nodes = nodes.filter((node) => node.id !== selectedId);
    edges = edges.filter(
      (edge) => edge.source !== selectedId && edge.target !== selectedId,
    );
    selectedId = null;
  }

  function isValidConnection(connection: Connection | Edge): boolean {
    if (!connection.source || !connection.target) return false;
    if (connection.source === connection.target) return false;
    const source = nodes.find((node) => node.id === connection.source);
    const target = nodes.find((node) => node.id === connection.target);
    if (!source || !target) return false;
    if (target.data.node.kind === "entry") return false;
    if (!connection.sourceHandle) return false;
    return !edges.some(
      (edge) =>
        edge.source === connection.source &&
        (edge.sourceHandle || "") === connection.sourceHandle,
    );
  }

  function connect(connection: Connection): void {
    if (!isValidConnection(connection)) return;
    const source = connection.source as string;
    const target = connection.target as string;
    const handle = connection.sourceHandle as string;
    edges = [
      ...edges,
      {
        id: `${source}-${handle}-${target}`,
        source,
        target,
        sourceHandle: handle,
        label: handle,
      },
    ];
  }
</script>

<div class="pipeline-editor">
  <div class="pipeline-toolbar">
    <label>
      Add node
      <select bind:value={addKind}>
        {#each NODE_KINDS as kind (kind)}
          <option value={kind}>{kindLabel(kind)}</option>
        {/each}
      </select>
    </label>
    <button type="button" onclick={addNode}>Add</button>
    <button
      type="button"
      class="secondary"
      disabled={!selectedId || selectedNode?.kind === "entry"}
      onclick={removeSelected}
    >
      Remove selected
    </button>
    <span class="hint">Drag from an output dot to the next node.</span>
  </div>

  <div class="pipeline-canvas">
    <SvelteFlow
      bind:nodes
      bind:edges
      {nodeTypes}
      fitView
      fitViewOptions={{ padding: 0.2 }}
      minZoom={0.15}
      maxZoom={1.5}
      connectionMode={ConnectionMode.Strict}
      deleteKey="Delete"
      onnodeclick={({ node }) => (selectedId = node.id)}
      onpaneclick={() => (selectedId = null)}
      onbeforedelete={async ({ nodes: toDelete }) =>
        !toDelete.some((node) => node.data.node.kind === "entry")}
      onconnect={connect}
      isValidConnection={isValidConnection}
    >
      <Background gap={18} />
      <Controls />
    </SvelteFlow>
  </div>

  {#if selectedNode}
    <div class="pipeline-config">
      <h3>Configure {nodeLabel(selectedNode)}</h3>

      <label>
        Label
        <input
          type="text"
          value={selectedNode.label || ""}
          placeholder={kindLabel(selectedNode.kind)}
          oninput={(event) => updateNode({ label: event.currentTarget.value })}
        />
      </label>

      {#if selectedNode.kind === "url"}
        <label>
          Action
          <select
            value={selectedNode.action || "block"}
            onchange={(event) =>
              updateNode({
                action: event.currentTarget.value === "allow" ? "allow" : "block",
              })}
          >
            <option value="block">Skip matching pages</option>
            <option value="allow">Only continue for matching pages</option>
          </select>
        </label>
        <label>
          URL patterns
          <textarea
            rows="5"
            spellcheck="false"
            placeholder="*://example.com/*&#10;*://*.example.com/*"
            value={(selectedNode.patterns || []).join("\n")}
            oninput={(event) =>
              updatePatterns("patterns", event.currentTarget.value)}
          ></textarea>
          <span class="hint">
            One URLPattern per line. An empty allow list fails this node.
          </span>
        </label>
      {:else if selectedNode.kind === "registry"}
        <label>
          Override patterns
          <textarea
            rows="4"
            spellcheck="false"
            placeholder="*://example.com/*"
            value={(selectedNode.allowPatterns || []).join("\n")}
            oninput={(event) =>
              updatePatterns("allowPatterns", event.currentTarget.value)}
          ></textarea>
          <span class="hint">
            Pages matching a registry are skipped unless they also match one of
            these patterns.
          </span>
        </label>
      {:else if selectedNode.kind === "min-chars" || selectedNode.kind === "quality"}
        <label>
          Minimum characters
          <input
            type="number"
            min="0"
            step="100"
            value={selectedNode.minChars ?? 500}
            oninput={(event) =>
              updateNode({
                minChars: Math.max(0, Number(event.currentTarget.value) || 0),
              })}
          />
          <span class="hint">0 disables the length check.</span>
        </label>
      {:else if selectedNode.kind === "skip"}
        <label>
          Skip reason
          <input
            type="text"
            value={selectedNode.reason || ""}
            placeholder="why this page was skipped"
            oninput={(event) => updateNode({ reason: event.currentTarget.value })}
          />
        </label>
      {:else if selectedNode.kind === "decision"}
        <p class="hint">
          Sends the URL, title and readability numbers to the server for a keep,
          skip or unsure answer. Only pages that reach this node are sent.
        </p>
      {:else if selectedNode.kind === "youtube"}
        <p class="hint">
          Passes video pages and fails channel, playlist, home and search pages.
        </p>
      {:else if selectedNode.kind === "seen"}
        <p class="hint">
          Fails pages captured within the recapture window set below. The skip
          is silent and is not written to the skip log.
        </p>
      {:else if selectedNode.kind === "entry"}
        <p class="hint">
          The graph starts here when a page finishes loading. There is exactly
          one entry node.
        </p>
      {:else if selectedNode.kind === "capture"}
        <p class="hint">Reaching this node saves the page to mem2.</p>
      {/if}
    </div>
  {/if}

  {#if errors.length}
    <ul class="pipeline-errors">
      {#each errors as error, index (index)}
        <li>{error}</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .pipeline-editor {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .pipeline-toolbar {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    flex-wrap: wrap;
  }

  .pipeline-toolbar label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    font-size: 12px;
    color: var(--dim, #9aa4b2);
  }

  .pipeline-toolbar select {
    min-width: 170px;
    padding: 8px 10px;
    border: 1px solid var(--line, #2c333d);
    border-radius: 7px;
    background: var(--panel, #1c2026);
    color: var(--fg, #e8eaed);
  }

  .pipeline-toolbar .hint {
    margin-left: auto;
  }

  .pipeline-canvas {
    height: 460px;
    border: 1px solid var(--line, #d8dee9);
    border-radius: 10px;
    overflow: hidden;
    background: #f8fafc;
  }

  .pipeline-config {
    border: 1px solid var(--line, #2c333d);
    border-radius: 10px;
    padding: 12px 14px;
    background: var(--panel, #1c2026);
  }

  .pipeline-config h3 {
    margin: 0 0 10px;
    font-size: 14px;
    color: var(--fg, #e8eaed);
  }

  .pipeline-config label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0 0 10px;
    font-size: 12px;
    color: var(--dim, #9aa4b2);
  }

  .pipeline-config input,
  .pipeline-config select,
  .pipeline-config textarea {
    font: inherit;
  }

  .pipeline-errors {
    margin: 0;
    padding: 10px 14px 10px 30px;
    border: 1px solid #fecaca;
    border-radius: 10px;
    background: #fef2f2;
    color: #991b1b;
    font-size: 12px;
  }
</style>
