<script lang="ts">
  import type { Tag } from "../types";

  interface Props {
    tags?: Tag[];
  }

  let { tags = [] }: Props = $props();
</script>

<div class="text-muted flex flex-wrap items-center gap-1.5 text-xs">
  {#each tags as tag (tag.kind + ":" + tag.label)}
    <span
      class="border-line inline-flex items-center gap-1 rounded-full border px-2 py-0.5"
      title={tag.kind}
    >
      {tag.label}
    </span>
  {/each}
</div>
