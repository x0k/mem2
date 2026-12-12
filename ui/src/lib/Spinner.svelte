<script lang="ts">
  import type { ClassValue } from "svelte/elements";

  import { uiString } from "./locale.js";
  import { localeManager } from "./locale.svelte.js";
  // Border-based spinner (Tailwind's animate-spin) replacing the Loader icon
  // + global `.spin` class. Colours are theme tokens from --mem2-* (theme.css).
  interface Props {
    size?: number;
    label?: string;
    class?: ClassValue;
  }

  let { size = 16, label = undefined, class: extra = "" }: Props = $props();

  const accessibleLabel = $derived(label ?? uiString(localeManager.locale, "loading"));
</script>

<span
  role="status"
  aria-label={accessibleLabel}
  class={[
    "border-muted/35 border-t-accent inline-block shrink-0 animate-spin rounded-full border-2 align-middle",
    extra,
  ]}
  style:width="{size}px"
  style:height="{size}px"
></span>
