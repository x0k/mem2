<script lang="ts">
  import type { Snippet } from "svelte";
  import type { ClassValue } from "svelte/elements";

  import type { UiIcon } from "./types";

  // Unified replacement for the extension's PanelHead (h1, 24px) and the web
  // SectionHeader/Panel header (h2, 16px semibold). Tailwind theme tokens
  // from --mem2-* (theme.css); see Button.svelte.
  interface Props {
    title: string;
    description?: string;
    id?: string;
    icon?: UiIcon;
    headingLevel?: 1 | 2 | 3;
    split?: boolean;
    actions?: Snippet;
    /** Richer description copy; rendered inside the description paragraph. */
    children?: Snippet;
    class?: ClassValue;
  }

  let {
    title,
    description,
    id,
    icon: Icon,
    headingLevel = 2,
    split = false,
    actions,
    children,
    class: extra = "",
  }: Props = $props();

  const headingTag = $derived(`h${headingLevel}` as "h1" | "h2" | "h3");

  const headingClasses: Record<number, string> = {
    1: "flex items-center gap-[9px] text-2xl font-semibold leading-[1.2] text-ink max-[820px]:text-[21px]",
    2: "flex items-center gap-2 text-base font-semibold text-ink",
    3: "flex items-center gap-2 text-sm font-semibold text-ink",
  };
  const iconClasses: Record<number, string> = {
    1: "size-[22px] shrink-0 text-accent",
    2: "size-[18px] shrink-0 text-accent",
    3: "size-[18px] shrink-0 text-accent",
  };
</script>

<div class={["flex flex-wrap items-start justify-between", split ? "gap-[18px]" : "gap-3", extra]}>
  <div class="min-w-0 flex-1">
    <svelte:element this={headingTag} {id} class={headingClasses[headingLevel]}>
      {#if Icon}<Icon class={iconClasses[headingLevel]} aria-hidden="true" />{/if}{title}
    </svelte:element>
    {#if children || description}
      <p class="mt-1 text-sm leading-6 text-muted">
        {#if children}{@render children()}{:else}{description}{/if}
      </p>
    {/if}
  </div>
  {#if actions}
    <div class="flex shrink-0 flex-wrap gap-2">{@render actions()}</div>
  {/if}
</div>
