import type { Attachment } from "svelte/attachments";

// Native-modal lifecycle shared by the app's dialogs: showModal() on
// mount, close on teardown. Optionally focuses the first element
// matching `focusSelector` after opening (keyboard users should not
// start on the header Close button).
export function modalDialog(focusSelector?: string): Attachment<HTMLDialogElement> {
  return (element) => {
    element.showModal();
    if (focusSelector) element.querySelector<HTMLElement>(focusSelector)?.focus();
    return () => element.close();
  };
}
