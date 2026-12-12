<script lang="ts">
  import ChevronDown from "~icons/lucide/chevron-down";

  let {
    expanded = $bindable(),
    label,
    detail = undefined,
  }: {
    expanded: boolean;
    label: string;
    detail?: string;
  } = $props();
</script>

<button
  type="button"
  class="border-line bg-canvas flex w-full cursor-pointer items-center gap-2 rounded-md border px-3 py-2 text-left"
  aria-expanded={expanded}
  onclick={() => (expanded = !expanded)}
>
  <ChevronDown
    class="text-muted size-4 shrink-0 transition-transform {expanded ? 'rotate-180' : ''}"
    aria-hidden="true"
  />
  <span class="text-sm font-semibold">{label}</span>
  {#if detail}
    <span class="text-muted text-xs">{detail}</span>
  {/if}
</button>
