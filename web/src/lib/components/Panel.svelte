<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    title?: string;
    description?: string;
    actions?: Snippet;
    class?: string;
    children: Snippet;
  }

  let { title, description, actions, class: extra = "", children }: Props = $props();
</script>

<section class={["border-line bg-panel rounded-lg border p-4", extra].join(" ")}>
  {#if title || description || actions}
    <div class="mb-3 flex flex-wrap items-start justify-between gap-3">
      <div>
        {#if title}<h2 class="text-base font-semibold">{title}</h2>{/if}
        {#if description}<p class="text-muted mt-1 text-sm leading-6">{description}</p>{/if}
      </div>
      {#if actions}<div class="flex flex-wrap gap-2">{@render actions()}</div>{/if}
    </div>
  {/if}
  {@render children()}
</section>
