<script lang="ts">
  import { Handle, Position } from "@xyflow/svelte";
  import type { ClassValue } from "svelte/elements";

  import type { UiIcon } from "./types";

  // Generic graph node card replacing the duplicated ConsolidationNode (web)
  // and PipelineNode (extension). Layout/typography are Tailwind utilities on
  // theme tokens; only the accent-driven border/background and the xyflow
  // Handles (which carry xyflow's own classes) need the small <style> below.
  interface FlowOutput {
    id: string;
    label: string;
  }

  interface Props {
    title: string;
    summary?: string;
    kindLabel?: string;
    icon?: UiIcon;
    accent?: string;
    outputs?: FlowOutput[];
    showTarget?: boolean;
    terminal?: boolean;
    selected?: boolean;
    ariaLabel?: string;
    class?: ClassValue;
  }

  let {
    title,
    summary,
    kindLabel,
    icon: Icon,
    accent = "var(--mem2-accent, #7fb4ff)",
    outputs = [],
    showTarget = true,
    terminal = false,
    selected = false,
    ariaLabel,
    class: extra = "",
  }: Props = $props();
</script>

<div
  class={[
    "mem2-flow-node",
    "text-ink w-[210px] rounded-[11px] p-[10px_12px_12px] text-xs shadow-[0_4px_16px_rgba(0,0,0,0.28)] transition-[border-color,box-shadow] duration-[120ms]",
    selected && "selected",
    terminal && "terminal",
    extra,
  ]}
  style:--mem2-node-accent={accent}
  aria-label={ariaLabel}
>
  {#if showTarget}
    <Handle type="target" position={Position.Left} class="in-handle" />
  {/if}

  <div class="flex min-w-0 items-center gap-1.5 font-semibold">
    {#if Icon}
      <Icon class="size-[14px] shrink-0 text-[var(--mem2-node-accent)]" aria-hidden="true" />
    {/if}
    <span class="flex-1 truncate">{title}</span>
  </div>

  {#if summary}
    <div class="text-muted mt-1 text-[11px] leading-[1.35] [overflow-wrap:anywhere]">
      {summary}
    </div>
  {/if}

  {#if kindLabel}
    <div class="text-faint mt-[3px] text-[9px] tracking-[0.05em] uppercase">
      {kindLabel}
    </div>
  {/if}

  {#if !terminal && outputs.length > 0}
    <div class="mt-2 grid gap-[3px]">
      {#each outputs as output (output.id)}
        <div class="relative flex min-h-4 items-center justify-between py-px">
          <span class="text-ink/80 min-w-0 truncate pr-1.5 text-[10px] tracking-[0.02em] uppercase">
            {output.label}
          </span>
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
  /* Accent-driven chrome only: --mem2-node-accent is set per node by the
     caller (default var(--mem2-accent)); the rest are --mem2-* tokens so both
     apps look identical. Handle rules must be global because xyflow renders
     those elements with its own classes. */
  .mem2-flow-node {
    --mem2-node-accent: var(--mem2-accent, #7fb4ff);
    border: 1px solid color-mix(in srgb, var(--mem2-node-accent) 42%, var(--mem2-line, #26262f));
    background: linear-gradient(
      180deg,
      color-mix(in srgb, var(--mem2-node-accent) 12%, var(--mem2-panel, #17171d)),
      var(--mem2-panel, #17171d) 58%
    );
  }

  .mem2-flow-node.selected {
    border-color: var(--mem2-node-accent);
    box-shadow:
      0 0 0 2px color-mix(in srgb, var(--mem2-node-accent) 38%, transparent),
      0 10px 28px rgb(0 0 0 / 38%);
  }

  .mem2-flow-node.terminal {
    border-width: 2px;
  }

  .mem2-flow-node :global(.output-handle) {
    right: -17px;
    width: 9px;
    height: 9px;
    border: 2px solid var(--mem2-canvas, #101014);
    background: var(--mem2-node-accent);
  }

  .mem2-flow-node :global(.handle-match),
  .mem2-flow-node :global(.handle-keep),
  .mem2-flow-node :global(.handle-pass) {
    background: var(--mem2-ok, #9ee6a8);
  }

  .mem2-flow-node :global(.handle-else),
  .mem2-flow-node :global(.handle-demote),
  .mem2-flow-node :global(.handle-fail),
  .mem2-flow-node :global(.handle-skip) {
    background: var(--mem2-warn, #f4d38a);
  }

  .mem2-flow-node :global(.handle-unsure) {
    background: #8b5cf6;
  }

  :global(.in-handle) {
    left: -6px;
    width: 9px;
    height: 9px;
    border: 2px solid var(--mem2-canvas, #101014);
    background: var(--mem2-muted, #9a9aa8);
  }
</style>
