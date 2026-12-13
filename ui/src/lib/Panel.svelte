<script lang="ts">
  import type { Snippet } from "svelte";
  import type { ClassValue } from "svelte/elements";

  import PanelHead from "./PanelHead.svelte";
  import type { UiIcon } from "./types";

  // Section wrapper (web Panel). Tailwind theme tokens from --mem2-*
  // (theme.css); see Button.svelte.
  interface Props {
    title?: string;
    description?: string;
    icon?: UiIcon;
    headingLevel?: 1 | 2 | 3;
    actions?: Snippet;
    class?: ClassValue;
    children: Snippet;
  }

  let {
    title,
    description,
    icon,
    headingLevel = 2,
    actions,
    class: extra = "",
    children,
  }: Props = $props();
</script>

<section class={["border-line bg-panel text-ink rounded-lg border p-4", extra]}>
  {#if title || description || actions}
    <div class="mb-3">
      <PanelHead title={title ?? ""} {description} {icon} {headingLevel} {actions} />
    </div>
  {/if}
  {@render children()}
</section>
