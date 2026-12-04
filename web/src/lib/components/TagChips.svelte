<script lang="ts">
  import type { Tag } from "../types";

  interface Props {
    tags?: Tag[];
    onremove?: ((tag: Tag) => void) | null;
  }

  let { tags = [], onremove = null }: Props = $props();
</script>

<div class="text-muted flex flex-wrap items-center gap-1.5 text-xs">
  {#each tags as tag (tag.kind + ":" + tag.label)}
    <span
      class={[
        "inline-flex items-center gap-1 rounded-full border px-2 py-0.5",
        tag.kind === "user" ? "border-accent/40 text-accent" : "border-line",
      ]}
      title={tag.kind}
    >
      {tag.label}
      {#if onremove && tag.kind === "user"}
        <button
          type="button"
          aria-label={`remove ${tag.label}`}
          onclick={() => onremove?.(tag)}
          class="text-muted hover:text-err transition-colors"
        >
          ×
        </button>
      {/if}
    </span>
  {/each}
</div>
