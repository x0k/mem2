<script lang="ts">
  import { Button } from "mem2-ui";

  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  // Label + input + optional Browse button + hint, shared by the wizard
  // and editor path fields. `browse` omitted renders no button (read-only
  // path kinds); `id` scopes the label association.
  let {
    value = $bindable(),
    label,
    id,
    placeholder = "~/Documents",
    hint = undefined,
    browse = undefined,
  }: {
    value: string | null | undefined;
    label: string;
    id: string;
    placeholder?: string;
    hint?: string;
    browse?: () => void;
  } = $props();
</script>

<div>
  <span id="{id}-label" class="text-muted text-[13px]">{label}</span>
  <div class="mt-1.5 flex items-stretch gap-2">
    <input class="field min-w-0 flex-1" aria-labelledby="{id}-label" bind:value {placeholder} />
    {#if browse}
      <Button class="shrink-0 self-stretch" disabled={app.busy !== null} onclick={browse}
        >{m.pathfield_browse()}</Button
      >
    {/if}
  </div>
  {#if hint}
    <p class="text-muted mt-1.5 text-xs leading-5">{hint}</p>
  {/if}
</div>
