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
  // `node.label` itself is stored data and stays untranslated; only the
  // kind/summary fallbacks come from the localized helpers.
  const title = $derived(nodeLabel(node));
  const summary = $derived(nodeSummary(node));
  const Icon = $derived(nodeIcons[node.kind]);
  const outputs = $derived(outputsFor(node));
  const terminal = $derived(node.kind === "capture" || node.kind === "skip");
  const shownKindLabel = $derived(
    node.kind !== "entry" && node.label && node.label !== kindLabelFor(node.kind)
      ? kindLabelFor(node.kind)
      : undefined,
  );

  // Mid-tone and token accents read on both themes.
  const accents: Record<string, string> = {
    entry: "var(--mem2-accent)",
    url: "#ec4899",
    seen: "#64748b",
    quality: "#f59e0b",
    decision: "#a855f7",
    capture: "var(--mem2-ok)",
    skip: "#f59e0b",
  };
</script>

<FlowNode
  {title}
  {summary}
  kindLabel={shownKindLabel}
  icon={Icon}
  accent={accents[node.kind]}
  {outputs}
  showTarget={node.kind !== "entry"}
  {terminal}
  {selected}
  ariaLabel={title}
/>
