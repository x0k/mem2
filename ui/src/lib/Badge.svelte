<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";

  // Tailwind theme tokens from --mem2-* (theme.css); see Button.svelte.
  type Variant = "default" | "muted" | "accent" | "warn" | "error" | "custom";

  interface Props extends HTMLAttributes<HTMLSpanElement> {
    variant?: Variant;
    children: Snippet;
  }

  let { variant = "default", class: extra = "", children, ...rest }: Props = $props();

  const variants: Record<Variant, string> = {
    default: "border-line",
    muted: "border-line text-muted",
    accent: "border-accent/40 text-accent",
    warn: "border-warn/40 text-warn",
    error: "border-err/40 text-err",
    // Caller-supplied colors, e.g. the storage-tier badges.
    custom: "",
  };
</script>

<span
  class={[
    "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs",
    variants[variant],
    extra,
  ]}
  {...rest}
>
  {@render children()}
</span>
