<script lang="ts">
  import type { Snippet } from "svelte";
  import type { HTMLAttributes } from "svelte/elements";

  // The one status box: inline by default (tinted surface, in flow),
  // or `floating` for a toast-style notification fixed at the
  // bottom-right with a neutral surface and a colored border only.
  // Optional `icon`/`action` slots sit in columns beside the content;
  // all behavior (when to show, timers, dismissal, icon choice and
  // coloring) lives in callers.
  type Variant = "error" | "success" | "warning" | "info";

  interface Props extends HTMLAttributes<HTMLDivElement> {
    variant?: Variant;
    floating?: boolean;
    icon?: Snippet;
    action?: Snippet;
    children: Snippet;
  }

  let {
    variant = "info",
    floating = false,
    icon,
    action,
    class: extra = "",
    children,
    ...rest
  }: Props = $props();

  const tinted: Record<Variant, string> = {
    error: "border-err/30 bg-err/10 text-err",
    success: "border-ok/30 bg-ok/10 text-ok",
    warning: "border-warn/30 bg-warn/10 text-warn",
    info: "border-accent/30 bg-accent/10 text-ink",
  };
  const borderOnly: Record<Variant, string> = {
    error: "border-err/40",
    success: "border-ok/40",
    warning: "border-warn/40",
    info: "border-line",
  };
  const columnsClass = $derived(
    icon && action
      ? "grid-cols-[auto_minmax(0,1fr)_auto]"
      : icon
        ? "grid-cols-[auto_minmax(0,1fr)]"
        : action
          ? "grid-cols-[minmax(0,1fr)_auto]"
          : "grid-cols-[minmax(0,1fr)]",
  );
</script>

<div
  role={floating ? "status" : variant === "error" ? "alert" : "status"}
  aria-live={floating ? "polite" : undefined}
  class={[
    "grid gap-[9px] border",
    floating
      ? "bg-panel-2 text-ink fixed right-6 bottom-6 z-[100] w-[min(440px,calc(100vw-32px))] rounded-[10px] p-[12px_13px] text-xs leading-[18px] shadow-[0_16px_44px_rgba(0,0,0,0.45)]"
      : "rounded-md px-3 py-2 text-sm",
    floating ? borderOnly[variant] : tinted[variant],
    columnsClass,
    extra,
  ]}
  {...rest}
>
  <!-- Single grid row spanning the box's full content height: each
       column stretches to it and centres its content, so the icon and
       action slots sit centred in their columns at any text length
       (no line-height-sized wrappers or offsets). -->
  {#if icon}
    <span class="grid place-items-center">{@render icon()}</span>
  {/if}
  <div class={["min-w-0 self-center", (floating || icon || action) && "[overflow-wrap:anywhere]"]}>
    {@render children()}
  </div>
  {#if action}
    <span class="grid place-items-center">{@render action()}</span>
  {/if}
</div>
