<script lang="ts">
  import type { Tag } from "../types";
  import Badge from "./Badge.svelte";

  interface Props {
    tags?: Tag[];
  }

  let { tags = [] }: Props = $props();
</script>

<div class="text-muted flex flex-wrap items-center gap-1.5 text-xs">
  {#each tags as tag (tag.kind + ":" + tag.label)}
    <Badge title={tag.kind}>{tag.label}</Badge>
  {/each}
</div>
