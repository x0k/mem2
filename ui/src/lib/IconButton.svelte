<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLButtonAttributes } from "svelte/elements";

  // Square ghost button for close/dismiss icon buttons. Tailwind theme
  // tokens from --mem2-* (theme.css); see Button.svelte.
  type Size = "sm" | "md";

  interface Props extends HTMLButtonAttributes {
    size?: Size;
    children: Snippet;
  }

  let { size = "sm", type = "button", class: extra = "", children, ...rest }: Props = $props();

  const sizes: Record<Size, string> = {
    sm: "size-6",
    md: "size-8",
  };
</script>

<button
  {type}
  class={[
    "text-muted hover:bg-panel-2 hover:text-ink focus-visible:outline-accent inline-grid cursor-pointer place-items-center rounded-md border border-transparent bg-transparent transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 disabled:cursor-default disabled:opacity-45",
    sizes[size],
    extra,
  ]}
  {...rest}
>
  {@render children()}
</button>
