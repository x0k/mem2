<script lang="ts">
  import { type NodeProps } from "@xyflow/svelte";
  import { FlowNode } from "mem2-ui";
  import { flowNodeCaption } from "mem2-ui/flow.js";

  import {
    kindLabel,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PolicyNodeData,
  } from "#lib/consolidation.ts";
  import { nodeAccents, policyIcons } from "#lib/policy-icons.ts";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PolicyNodeData).node);
  // Unknown kinds (e.g. from a newer server) fall back instead of crashing.
  const Icon = $derived(policyIcons[node.kind] ?? policyIcons.entry);
  const terminal = $derived(
    node.kind === "settle" || node.kind === "remove" || node.kind === "defer",
  );
  // The kind caption only appears when a custom label replaced the default.
  const caption = $derived(flowNodeCaption(node.kind, node.label, kindLabel));
</script>

<FlowNode
  title={nodeLabel(node)}
  summary={nodeSummary(node)}
  kindLabel={caption}
  icon={Icon}
  accent={nodeAccents[node.kind] ?? nodeAccents.entry}
  outputs={outputsFor(node)}
  showTarget={node.kind !== "entry"}
  {terminal}
  {selected}
/>
