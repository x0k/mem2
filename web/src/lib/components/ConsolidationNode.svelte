<script lang="ts">
  import { Handle, Position, type NodeProps } from "@xyflow/svelte";

  import {
    kindLabel,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PolicyNodeData,
  } from "#lib/consolidation.ts";
  import { policyIcons } from "#lib/policy-icons.ts";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PolicyNodeData).node);
  const Icon = $derived(policyIcons[node.kind]);
  const outputs = $derived(outputsFor(node));
  const terminal = $derived(
    node.kind === "demote" || node.kind === "defer" || node.kind === "stub",
  );
</script>

<div
  class={["policy-node", `kind-${node.kind}`, { selected, terminal }]}
  aria-label={nodeLabel(node)}
>
  {#if node.kind !== "entry"}
    <Handle type="target" position={Position.Left} class="in-handle" />
  {/if}

  <div class="node-head">
    <Icon class="glyph" aria-hidden="true" />
    <span class="title">{nodeLabel(node)}</span>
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
  .policy-node {
    --node-accent: #7fb4ff;
    width: 210px;
    padding: 10px 12px 12px;
    border: 1px solid color-mix(in srgb, var(--node-accent) 42%, #26262f);
    border-radius: 11px;
    background: linear-gradient(
      180deg,
      color-mix(in srgb, var(--node-accent) 12%, #17171d),
      #17171d 58%
    );
    box-shadow: 0 4px 16px rgb(0 0 0 / 28%);
    color: #e6e6ec;
    font-size: 12px;
    transition:
      border-color 120ms ease,
      box-shadow 120ms ease;
  }

  .policy-node.selected {
    border-color: var(--node-accent);
    box-shadow:
      0 0 0 2px color-mix(in srgb, var(--node-accent) 38%, transparent),
      0 10px 28px rgb(0 0 0 / 38%);
  }

  .policy-node.terminal {
    border-width: 2px;
  }

  .kind-entry {
    --node-accent: #7fb4ff;
  }

  .kind-domain {
    --node-accent: #f472b6;
  }

  .kind-url {
    --node-accent: #93c5fd;
  }

  .kind-source {
    --node-accent: #fbbf24;
  }

  .kind-verbatim {
    --node-accent: #94a3b8;
  }

  .kind-readability {
    --node-accent: #5eead4;
  }

  .kind-visits {
    --node-accent: #38bdf8;
  }

  .kind-age {
    --node-accent: #fb923c;
  }

  .kind-model {
    --node-accent: #c084fc;
  }

  .kind-demote {
    --node-accent: #f4d38a;
  }

  .kind-stub {
    --node-accent: #fca5a5;
  }

  .kind-defer {
    --node-accent: #a3e6e0;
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

  .summary {
    margin-top: 4px;
    color: #9a9aa8;
    font-size: 11px;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .kind {
    margin-top: 3px;
    color: #6b6b7a;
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
    border: 2px solid #101014;
    background: #7fb4ff;
  }

  .outputs :global(.handle-match),
  .outputs :global(.handle-keep) {
    background: #9ee6a8;
  }

  .outputs :global(.handle-else),
  .outputs :global(.handle-demote) {
    background: #f4d38a;
  }

  .outputs :global(.handle-unsure) {
    background: #c4b5fd;
  }

  :global(.in-handle) {
    left: -6px;
    width: 9px;
    height: 9px;
    border: 2px solid #101014;
    background: #9a9aa8;
  }
</style>
