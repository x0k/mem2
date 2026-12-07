<script lang="ts">
  import { useSvelteFlow, useUpdateNodeInternals } from "@xyflow/svelte";

  let { active = true }: { active?: boolean } = $props();
  const { fitView, getNodes } = useSvelteFlow();
  const updateNodeInternals = useUpdateNodeInternals();

  // Inactive tabs are display:none. A graph that mounts while hidden measures its
  // nodes as 0×0, so their handles are never anchored and SvelteFlow skips the
  // edges. Once the tab is shown, re-measure every node so the edge layout is
  // rebuilt, and fit the view the first time the canvas becomes visible.
  let fitted = false;

  $effect(() => {
    if (!active) return;
    requestAnimationFrame(() => {
      const ids = getNodes().map((node) => node.id);
      if (ids.length) updateNodeInternals(ids);
      requestAnimationFrame(() => {
        if (fitted) return;
        fitted = true;
        void fitView({ padding: 0.25 });
      });
    });
  });
</script>
