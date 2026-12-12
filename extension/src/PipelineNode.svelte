<script lang="ts">
  import type { NodeProps } from "@xyflow/svelte";
  import { FlowNode } from "mem2-ui";
  import { flowNodeCaption } from "mem2-ui/flow.js";

  import { nodeAccents, nodeIcons } from "./icons";
  import {
    kindLabel as kindLabelFor,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PipelineNodeData,
  } from "./pipeline-ui";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PipelineNodeData).node);
  // `node.label` itself is stored data and stays untranslated; only the
  // kind/summary fallbacks come from the localized helpers.
  const title = $derived(nodeLabel(node));
  const summary = $derived(nodeSummary(node));
  const Icon = $derived(nodeIcons[node.kind]);
  const outputs = $derived(outputsFor(node));
  const terminal = $derived(node.kind === "capture" || node.kind === "skip");
  const shownKindLabel = $derived(flowNodeCaption(node.kind, node.label, kindLabelFor));
</script>

<FlowNode
  {title}
  {summary}
  kindLabel={shownKindLabel}
  icon={Icon}
  accent={nodeAccents[node.kind]}
  {outputs}
  showTarget={node.kind !== "entry"}
  {terminal}
  {selected}
  ariaLabel={title}
/>
