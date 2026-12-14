<script lang="ts">
  import Button from "./Button.svelte";
  import { answerConfirm, confirmState } from "./confirm.svelte";

  interface Props {
    /** Fallbacks when a confirmation carries no label of its own; the
     * host localizes these (the UI package has no catalog of its own). */
    defaultTitle: string;
    defaultConfirmLabel: string;
    defaultCancelLabel: string;
  }
  let { defaultTitle, defaultConfirmLabel, defaultCancelLabel }: Props = $props();

  let dialog = $state<HTMLDialogElement | null>(null);
  $effect(() => {
    const element = dialog;
    if (!element) return;
    if (confirmState.open && !element.open) {
      element.showModal();
    } else if (!confirmState.open && element.open) {
      element.close();
    }
  });
  function cancel(event?: Event): void {
    event?.preventDefault();
    answerConfirm(false);
  }
  function accept(): void {
    answerConfirm(true);
  }
</script>

<dialog
  bind:this={dialog}
  oncancel={cancel}
  onclick={(event) => {
    if (event.target === event.currentTarget) cancel();
  }}
  class="border-line bg-panel text-ink m-auto w-[min(92vw,28rem)] rounded-xl border p-0 shadow-2xl backdrop:bg-black/70"
>
  <form
    method="dialog"
    onsubmit={(event) => {
      event.preventDefault();
      accept();
    }}
    class="space-y-4 p-5"
  >
    <h2 class="text-base font-semibold">{confirmState.title || defaultTitle}</h2>
    <p class="text-muted text-sm leading-6">{confirmState.message}</p>
    <div class="flex justify-end gap-2">
      <Button onclick={() => cancel()}>{confirmState.cancelLabel || defaultCancelLabel}</Button>
      <Button type="submit" variant={confirmState.danger ? "danger" : "primary"}>
        {confirmState.confirmLabel || defaultConfirmLabel}
      </Button>
    </div>
  </form>
</dialog>
