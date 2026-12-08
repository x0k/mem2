<script lang="ts">
  import type { TagCount, TagMode } from "../types";

  interface Props {
    tags?: TagCount[];
    selected?: string[];
    mode?: TagMode;
    label?: string;
    id?: string;
  }

  let {
    tags = [],
    selected = $bindable([]),
    mode = $bindable<TagMode>("any"),
    label = "Tags",
    id = "tag-filter",
  }: Props = $props();

  let available = $derived(tags.filter((tag) => !selected.some((picked) => picked === tag.label)));

  function add(label: string): void {
    const value = label.trim().toLowerCase();
    if (!value || selected.includes(value)) return;
    selected = [...selected, value];
  }

  function remove(label: string): void {
    selected = selected.filter((picked) => picked !== label);
    if (selected.length < 2) mode = "any";
  }
</script>

<div class="space-y-1">
  <span class="text-muted block text-xs">{label}</span>
  <div class="flex flex-wrap items-center gap-1.5">
    {#each selected as label (label)}
      <span
        class="border-line bg-panel inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs"
      >
        {label}
        <button
          type="button"
          class="text-muted hover:text-ink"
          aria-label={`remove ${label}`}
          onclick={() => remove(label)}
        >
          ×
        </button>
      </span>
    {/each}
    <select
      class="field-sm"
      aria-label={`add ${label.toLowerCase()}`}
      onchange={(event) => {
        add(event.currentTarget.value);
        event.currentTarget.value = "";
      }}
    >
      <option value="">add a tag…</option>
      {#each available as tag (tag.kind + ":" + tag.label)}
        <option value={tag.label}>{tag.kind}: {tag.label} ({tag.count})</option>
      {/each}
    </select>
    {#if selected.length > 1}
      <label class="text-muted flex items-center gap-1 text-xs" for={`${id}-mode`}>
        match
        <select id={`${id}-mode`} class="field-sm" bind:value={mode}>
          <option value="any">any</option>
          <option value="all">all</option>
        </select>
        {selected.length} tags
      </label>
    {/if}
  </div>
</div>
