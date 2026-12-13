<script lang="ts">
  import type { Snippet } from "svelte";
  import type { ClassValue } from "svelte/elements";

  // Dumb styled box fixed at the bottom-right corner: an optional
  // icon slot, the content, and an optional action slot (typically
  // the caller's dismiss button). All behavior lives in callers:
  // when to show, timers, dismissal, icon choice and coloring.
  // `variant` only picks the border color, like Alert's does.
  interface Props {
    variant?: "success" | "error" | "warning" | "info";
    icon?: Snippet;
    action?: Snippet;
    class?: ClassValue;
    children: Snippet;
  }

  let { variant = "info", icon, action, class: extra = "", children }: Props = $props();

  const borderClass = $derived(
    variant === "success"
      ? "border-ok/40"
      : variant === "error"
        ? "border-err/40"
        : variant === "warning"
          ? "border-warn/40"
          : "border-line",
  );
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
  class={[
    "bg-panel-2 text-ink fixed right-6 bottom-6 z-[100] grid w-[min(440px,calc(100vw-32px))] gap-[9px] rounded-[10px] border p-[12px_13px] text-xs leading-[18px] shadow-[0_16px_44px_rgba(0,0,0,0.45)]",
    columnsClass,
    borderClass,
    extra,
  ]}
  role="status"
  aria-live="polite"
>
  <!-- Single grid row spanning the toast's full content height: each
       column stretches to it and centres its content, so whatever the
       caller puts in the icon/action slots sits centred in its column
       at any text length (no line-height-sized wrappers or offsets). -->
  {#if icon}
    <span class="grid place-items-center">{@render icon()}</span>
  {/if}
  <span class="min-w-0 self-center [overflow-wrap:anywhere]">{@render children()}</span>
  {#if action}
    <span class="grid place-items-center">{@render action()}</span>
  {/if}
</div>
