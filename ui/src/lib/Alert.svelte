<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";

  // Tailwind theme tokens from --mem2-* (theme.css); see Button.svelte.
  type Variant = "error" | "success" | "warning" | "info";

  interface Props extends HTMLAttributes<HTMLDivElement> {
    variant?: Variant;
    children: Snippet;
  }

  let { variant = "info", class: extra = "", children, ...rest }: Props = $props();

  const styles: Record<Variant, string> = {
    error: "border-err/30 bg-err/10 text-err",
    success: "border-ok/30 bg-ok/10 text-ok",
    warning: "border-warn/30 bg-warn/10 text-warn",
    info: "border-accent/30 bg-accent/10 text-ink",
  };
</script>

<div
  role={variant === "error" ? "alert" : "status"}
  class={["rounded-md border px-3 py-2 text-sm", styles[variant], extra]}
  {...rest}
>
  {@render children()}
</div>
