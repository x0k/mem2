<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    title: string;
    description?: string;
    id?: string;
    actions?: Snippet;
    class?: string;
  }

  let { title, description, id, actions, class: extra = "" }: Props = $props();
</script>

<div class={["mb-3", extra].join(" ")}>
  <div class="flex flex-wrap items-start justify-between gap-3">
    <div>
      <h2 {id} class="text-base font-semibold">{title}</h2>
      {#if description}
        <p class="text-muted mt-1 text-sm leading-6">{description}</p>
      {/if}
    </div>
    {#if actions}
      <div class="flex flex-wrap gap-2">{@render actions()}</div>
    {/if}
  </div>
</div>
