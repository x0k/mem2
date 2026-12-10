<script lang="ts">
  import type { NodeProps } from "@xyflow/svelte";
  import { FlowNode } from "mem2-ui";

  import { nodeIcons } from "./icons";
  import {
    kindLabel as kindLabelFor,
    nodeLabel,
    nodeSummary,
    outputsFor,
    type PipelineNodeData,
  } from "./pipeline-ui";

  let { data, selected }: NodeProps = $props();
  const node = $derived((data as PipelineNodeData).node);
  const Icon = $derived(nodeIcons[node.kind]);
  const outputs = $derived(outputsFor(node));
  const terminal = $derived(node.kind === "capture" || node.kind === "skip");
  const shownKindLabel = $derived(
    node.kind !== "entry" && node.label && node.label !== kindLabelFor(node.kind)
      ? kindLabelFor(node.kind)
      : undefined,
  );

  const accents: Record<string, string> = {
    entry: "#7fb4ff",
    url: "#f472b6",
    seen: "#94a3b8",
    quality: "#fbbf24",
    decision: "#c084fc",
    capture: "#9ee6a8",
    skip: "#fbbf24",
  };
</script>

<FlowNode
  title={nodeLabel(node)}
  summary={nodeSummary(node)}
  kindLabel={shownKindLabel}
  icon={Icon}
  accent={accents[node.kind]}
  {outputs}
  showTarget={node.kind !== "entry"}
  {terminal}
  {selected}
  ariaLabel={nodeLabel(node)}
/>
