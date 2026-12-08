<script lang="ts">
  import Button from "./components/Button.svelte";
  import { answerConfirm, confirmState } from "./confirm.svelte";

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
    <h2 class="text-base font-semibold">{confirmState.title}</h2>
    <p class="text-muted text-sm leading-6">{confirmState.message}</p>
    <div class="flex justify-end gap-2">
      <Button onclick={() => cancel()}>{confirmState.cancelLabel}</Button>
      <Button type="submit" variant={confirmState.danger ? "danger" : "primary"}>
        {confirmState.confirmLabel}
      </Button>
    </div>
  </form>
</dialog>
