<script lang="ts">
  import { type UiIcon } from "mem2-ui/types.js";
  import ChevronDown from "~icons/lucide/chevron-down";

  let {
    expanded = $bindable(),
    label,
    detail = undefined,
    icon = undefined,
  }: {
    expanded: boolean;
    label: string;
    detail?: string;
    icon?: UiIcon;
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
  {#if icon}
    {@const Icon = icon}
    <Icon class="size-4 shrink-0" aria-hidden="true" />
  {/if}
  <span class="text-sm font-semibold">{label}</span>
  {#if detail}
    <span class="text-muted text-xs">{detail}</span>
  {/if}
</button>
