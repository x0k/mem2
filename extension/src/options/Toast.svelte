<script lang="ts">
  import { icons } from "../icons";

  let {
    text,
    kind,
    ondismiss,
  }: {
    text: string;
    kind: string;
    ondismiss: () => void;
  } = $props();

  const CheckIcon = icons.check;
  const FailedIcon = icons.failed;
  const InfoIcon = icons.info;
  const CloseIcon = icons.close;
</script>

<div class="toast {kind}" role="status" aria-live="polite">
  {#if kind === "ok"}
    <CheckIcon class="icon-sm toast-icon" aria-hidden="true" />
  {:else if kind === "err"}
    <FailedIcon class="icon-sm toast-icon" aria-hidden="true" />
  {:else}
    <InfoIcon class="icon-sm toast-icon" aria-hidden="true" />
  {/if}
  <span class="toast-text">{text}</span>
  <button type="button" class="toast-close" aria-label="Dismiss" onclick={ondismiss}>
    <CloseIcon class="icon-sm" aria-hidden="true" />
  </button>
</div>

<style>
  .toast {
    position: fixed;
    right: 22px;
    bottom: 22px;
    z-index: 100;
    display: flex;
    align-items: flex-start;
    gap: 9px;
    width: min(440px, calc(100vw - 32px));
    padding: 12px 13px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: #1b2129;
    box-shadow: 0 16px 44px rgb(0 0 0 / 45%);
    color: var(--fg);
    font-size: 12px;
    line-height: 18px;
  }

  .toast.ok {
    border-color: #2e5c37;
  }

  .toast.err {
    border-color: #5c2e2e;
  }

  .toast-icon {
    flex: none;
    width: 16px;
    height: 16px;
    margin-top: 1px;
    color: var(--dim);
  }

  .toast.ok :global(.toast-icon) {
    color: var(--ok);
  }

  .toast.err :global(.toast-icon) {
    color: var(--err);
  }

  .toast-text {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .toast-close {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    margin-top: -3px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--dim);
  }

  .toast-close:hover {
    background: color-mix(in srgb, var(--err) 14%, transparent);
    color: var(--err);
    filter: none;
  }
</style>
