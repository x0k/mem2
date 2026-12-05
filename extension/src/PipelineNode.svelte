<script lang="ts">
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";
  import {
    kindLabel,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PipelineNodeData,
  } from "./pipeline-ui";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PipelineNodeData).node);
  const outputs = $derived(outputsFor(node.kind));
  const terminal = $derived(node.kind === "capture" || node.kind === "skip");
</script>

<div
  class="pipeline-node kind-{node.kind}"
  class:selected
  class:terminal
>
  {#if node.kind !== "entry"}
    <Handle type="target" position={Position.Left} />
  {/if}

  <header>
    <span class="glyph">
      {node.kind === "capture"
        ? "◆"
        : node.kind === "skip"
          ? "■"
          : node.kind === "decision"
            ? "?"
            : "•"}
    </span>
    <span class="title">{nodeLabel(node)}</span>
  </header>
  <p class="summary">{nodeSummary(node)}</p>
  {#if node.kind !== "entry" && node.label && node.label !== kindLabel(node.kind)}
    <p class="kind">{kindLabel(node.kind)}</p>
  {/if}

  {#if !terminal}
    <div class="outputs">
      {#each outputs as output (output.id)}
        <div class="output">
          <span class="output-label">{output.label}</span>
          <Handle
            type="source"
            position={Position.Right}
            id={output.id}
            class="output-handle handle-{output.id}"
          />
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .pipeline-node {
    width: 190px;
    border: 1px solid #b9c3d3;
    border-radius: 10px;
    background: #fff;
    box-shadow: 0 2px 8px rgb(15 23 42 / 8%);
    color: #1e293b;
    font-size: 12px;
    padding: 10px 12px 12px;
  }

  .pipeline-node.selected {
    border-color: #2563eb;
    box-shadow: 0 0 0 2px rgb(37 99 235 / 20%);
  }

  .pipeline-node.terminal {
    border-width: 2px;
  }

  .kind-capture {
    border-color: #15803d;
    background: #f0fdf4;
  }

  .kind-skip {
    border-color: #b45309;
    background: #fffbeb;
  }

  .kind-decision {
    border-color: #7c3aed;
    background: #faf5ff;
  }

  header {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
  }

  .glyph {
    color: #64748b;
  }

  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .summary {
    margin: 4px 0 0;
    color: #64748b;
    font-size: 11px;
    line-height: 1.35;
  }

  .kind {
    margin: 2px 0 0;
    color: #94a3b8;
    font-size: 10px;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .outputs {
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .output {
    position: relative;
    display: flex;
    justify-content: flex-end;
    padding: 2px 0;
  }

  .output-label {
    color: #475569;
    font-size: 10px;
    letter-spacing: 0.02em;
    text-transform: uppercase;
  }

  .outputs :global(.output-handle) {
    right: -17px;
    width: 8px;
    height: 8px;
    background: #2563eb;
    border: 2px solid #fff;
  }

  .outputs :global(.handle-fail),
  .outputs :global(.handle-skip) {
    background: #b45309;
  }

  .outputs :global(.handle-keep) {
    background: #15803d;
  }

  .outputs :global(.handle-unsure) {
    background: #7c3aed;
  }
</style>
