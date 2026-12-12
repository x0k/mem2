<script lang="ts">
  // Port of the extension's options Toast. Icons come straight from
  // unplugin-icons (available in both consumers) and get Tailwind size
  // classes; colours are theme tokens from --mem2-* (theme.css).
  import CheckIcon from "~icons/lucide/circle-check";
  import FailedIcon from "~icons/lucide/circle-x";
  import InfoIcon from "~icons/lucide/info";
  import CloseIcon from "~icons/lucide/x";

  import { uiString } from "./locale.js";
  import { localeManager } from "./locale.svelte.js";

  let {
    text,
    kind,
    ondismiss,
  }: {
    text: string;
    kind: string;
    ondismiss: () => void;
  } = $props();

  const borderClass = $derived(
    kind === "ok" ? "border-ok/40" : kind === "err" ? "border-err/40" : "border-line",
  );
  const iconClass = $derived(
    kind === "ok"
      ? "size-4 shrink-0 text-ok"
      : kind === "err"
        ? "size-4 shrink-0 text-err"
        : "size-4 shrink-0 text-muted",
  );
</script>

<div
  class={[
    "bg-panel-2 text-ink fixed right-6 bottom-6 z-[100] flex w-[min(440px,calc(100vw-32px))] items-start gap-[9px] rounded-[10px] border p-[12px_13px] text-xs leading-[18px] shadow-[0_16px_44px_rgba(0,0,0,0.45)]",
    borderClass,
  ]}
  role="status"
  aria-live="polite"
>
  {#if kind === "ok"}
    <CheckIcon class={iconClass} aria-hidden="true" />
  {:else if kind === "err"}
    <FailedIcon class={iconClass} aria-hidden="true" />
  {:else}
    <InfoIcon class={iconClass} aria-hidden="true" />
  {/if}
  <span class="min-w-0 flex-1 [overflow-wrap:anywhere]">{text}</span>
  <!-- Plain button with Tailwind classes (not shared Button/IconButton) to
       keep the compact dismiss look and its error-coloured hover. -->
  <button
    type="button"
    class="text-muted hover:bg-err/15 hover:text-err grid size-6 shrink-0 cursor-pointer place-items-center rounded-md bg-transparent transition-colors"
    aria-label={uiString(localeManager.locale, "dismiss")}
    onclick={ondismiss}
  >
    <CloseIcon class="size-4" aria-hidden="true" />
  </button>
</div>
