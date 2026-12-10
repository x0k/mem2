<script lang="ts">
  import type { ClassValue } from "svelte/elements";
  // Border-based spinner (Tailwind's animate-spin) replacing the Loader icon
  // + global `.spin` class. Colours are theme tokens from --mem2-* (theme.css).
  interface Props {
    size?: number;
    label?: string;
    class?: ClassValue;
  }

  let { size = 16, label = "Loading", class: extra = "" }: Props = $props();
</script>

<span
  role="status"
  aria-label={label}
  class={[
    "inline-block shrink-0 animate-spin rounded-full border-2 border-muted/35 border-t-accent align-middle",
    extra,
  ]}
  style:width="{size}px"
  style:height="{size}px"
></span>
