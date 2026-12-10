<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";

  // Colours are Tailwind theme tokens (bg-panel, text-accent, ...), defined
  // from --mem2-* in theme.css; `lg` keeps the extension's old button size.
  type Variant = "primary" | "secondary" | "danger" | "danger-ghost" | "ghost";
  type Size = "sm" | "md" | "lg";

  interface Props extends HTMLButtonAttributes {
    variant?: Variant;
    size?: Size;
    children: Snippet;
  }

  let {
    variant = "secondary",
    size = "md",
    type = "button",
    class: extra = "",
    children,
    ...rest
  }: Props = $props();

  const variants: Record<Variant, string> = {
    primary: "border-accent/40 bg-accent-soft text-ink hover:bg-accent/20",
    secondary: "border-line bg-panel-2 text-ink hover:border-accent",
    danger: "border-err/40 bg-err/10 text-err hover:bg-err/20",
    "danger-ghost": "border-transparent bg-transparent text-err hover:bg-err/10",
    ghost: "border-transparent bg-transparent text-muted hover:bg-panel-2 hover:text-ink",
  };
  const sizes: Record<Size, string> = {
    sm: "px-2 py-1 text-xs",
    md: "px-3 py-1.5 text-sm",
    lg: "px-3.5 py-2 text-sm font-semibold",
  };
</script>

<button
  {type}
  class={[
    "inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50",
    variants[variant],
    sizes[size],
    extra,
  ]}
  {...rest}
>
  {@render children()}
</button>
