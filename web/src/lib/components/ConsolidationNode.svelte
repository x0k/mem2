<script lang="ts">
  import { type NodeProps } from "@xyflow/svelte";
  import { FlowNode } from "mem2-ui";

  import {
    kindLabel,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PolicyNodeData,
  } from "#lib/consolidation.ts";
  import { policyIcons } from "#lib/policy-icons.ts";
  // Accent per node kind; the shared FlowNode owns the card layout, handles
  // and typography (same component the extension's pipeline nodes use).
  // Mid-tones (and tokens for entry/settle) read on both themes.
  const ACCENTS: Record<string, string> = {
    entry: "var(--mem2-accent)",
    domain: "#ec4899",
    url: "#3b82f6",
    source: "#f59e0b",
    readability: "#14b8a6",
    visits: "#0ea5e9",
    age: "#f97316",
    model: "#a855f7",
    settle: "var(--mem2-warn)",
    remove: "#ef4444",
    defer: "#0d9488",
  };
  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PolicyNodeData).node);
  // Unknown kinds (e.g. from a newer server) fall back instead of crashing.
  const Icon = $derived(policyIcons[node.kind] ?? policyIcons.entry);
  const terminal = $derived(
    node.kind === "settle" || node.kind === "remove" || node.kind === "defer",
  );
  // The kind caption only appears when a custom label replaced the default.
  const caption = $derived(
    node.kind !== "entry" && node.label && node.label !== kindLabel(node.kind)
      ? kindLabel(node.kind)
      : undefined,
  );
</script>

<FlowNode
  title={nodeLabel(node)}
  summary={nodeSummary(node)}
  kindLabel={caption}
  icon={Icon}
  accent={ACCENTS[node.kind] ?? ACCENTS.entry}
  outputs={outputsFor(node)}
  showTarget={node.kind !== "entry"}
  {terminal}
  {selected}
/>
