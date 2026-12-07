<script lang="ts">
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";
  import {
    kindLabel,
    nodeDoesNothing,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PipelineNodeData,
  } from "./pipeline-ui";
  import { nodeIcons } from "./icons";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PipelineNodeData).node);
  const Icon = $derived(nodeIcons[node.kind]);
  const outputs = $derived(outputsFor(node));
  const terminal = $derived(node.kind === "capture" || node.kind === "skip");
  const noop = $derived(nodeDoesNothing(node));
</script>

<div
  class="pipeline-node kind-{node.kind}"
  class:selected
  class:terminal
  class:noop
  aria-label={nodeLabel(node)}
>
  {#if node.kind !== "entry"}
    <Handle type="target" position={Position.Left} class="in-handle" />
  {/if}

  <div class="node-head">
    <Icon class="glyph" aria-hidden="true" />
    <span class="title">{nodeLabel(node)}</span>
    {#if noop}
      <span class="noop-badge" title="This node has no rules and cannot change the outcome">
        no-op
      </span>
    {/if}
  </div>

  <div class="summary">{nodeSummary(node)}</div>

  {#if node.kind !== "entry" && node.label && node.label !== kindLabel(node.kind)}
    <div class="kind">{kindLabel(node.kind)}</div>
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
    --node-accent: #60a5fa;
    width: 210px;
    padding: 10px 12px 12px;
    border: 1px solid color-mix(in srgb, var(--node-accent) 42%, #334155);
    border-radius: 11px;
    background:
      linear-gradient(
        180deg,
        color-mix(in srgb, var(--node-accent) 12%, #151a21),
        #151a21 58%
      );
    box-shadow: 0 4px 16px rgb(0 0 0 / 28%);
    color: #e8eaed;
    font-size: 12px;
    transition:
      border-color 120ms ease,
      box-shadow 120ms ease;
  }

  .pipeline-node.selected {
    border-color: var(--node-accent);
    box-shadow:
      0 0 0 2px color-mix(in srgb, var(--node-accent) 38%, transparent),
      0 10px 28px rgb(0 0 0 / 38%);
  }

  .pipeline-node.terminal {
    border-width: 2px;
  }

  .pipeline-node.noop {
    border-style: dashed;
    opacity: 0.78;
  }

  .kind-entry {
    --node-accent: #60a5fa;
  }

  .kind-url {
    --node-accent: #f472b6;
  }

  .kind-switch {
    --node-accent: #22d3ee;
  }

  .kind-registry {
    --node-accent: #a78bfa;
  }

  .kind-youtube {
    --node-accent: #fb7185;
  }

  .kind-seen {
    --node-accent: #94a3b8;
  }

  .kind-min-chars,
  .kind-quality {
    --node-accent: #fbbf24;
  }

  .kind-decision {
    --node-accent: #c084fc;
  }

  .kind-capture {
    --node-accent: #4ade80;
  }

  .kind-skip {
    --node-accent: #f59e0b;
  }

  .node-head {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-weight: 600;
  }

  .glyph {
    flex: none;
    width: 14px;
    height: 14px;
    color: var(--node-accent);
    stroke-width: 2;
  }

  .title {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .noop-badge {
    flex: none;
    padding: 1px 5px;
    border: 1px dashed color-mix(in srgb, var(--node-accent) 60%, transparent);
    border-radius: 999px;
    color: var(--node-accent);
    font-size: 9px;
    font-weight: 700;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  .summary {
    margin-top: 4px;
    color: #94a3b8;
    font-size: 11px;
    line-height: 1.35;
  }

  .kind {
    margin-top: 3px;
    color: #64748b;
    font-size: 9px;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .outputs {
    display: grid;
    gap: 3px;
    margin-top: 8px;
  }

  .output {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 16px;
    padding: 1px 0;
  }

  .output-label {
    min-width: 0;
    padding-right: 6px;
    overflow: hidden;
    color: #cbd5e1;
    font-size: 10px;
    letter-spacing: 0.02em;
    text-overflow: ellipsis;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .outputs :global(.output-handle) {
    right: -17px;
    width: 9px;
    height: 9px;
    border: 2px solid #0f1318;
    background: #60a5fa;
  }

  .outputs :global(.handle-fail),
  .outputs :global(.handle-skip) {
    background: #fbbf24;
  }

  .outputs :global(.handle-keep),
  .outputs :global(.handle-pass) {
    background: #4ade80;
  }

  .outputs :global(.handle-unsure) {
    background: #c4b5fd;
  }

  :global(.in-handle) {
    left: -6px;
    width: 9px;
    height: 9px;
    border: 2px solid #0f1318;
    background: #94a3b8;
  }
</style>
