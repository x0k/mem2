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
  const ACCENTS: Record<string, string> = {
    entry: "#7fb4ff",
    domain: "#f472b6",
    url: "#93c5fd",
    source: "#fbbf24",
    readability: "#5eead4",
    visits: "#38bdf8",
    age: "#fb923c",
    model: "#c084fc",
    settle: "#f4d38a",
    remove: "#f87171",
    defer: "#a3e6e0",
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
