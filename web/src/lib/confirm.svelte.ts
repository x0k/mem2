// The confirm state/dialog live in mem2-ui (shared with the collector
// GUI); this shim keeps the existing `#lib/confirm.svelte` import path.
// Default labels come from the ConfirmDialog mounted in the root layout.
export {
  answerConfirm,
  askConfirm,
  confirmState,
  type ConfirmOptions,
} from "mem2-ui/confirm.svelte.js";
