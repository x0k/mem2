export interface ConfirmOptions {
  title?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  danger?: boolean;
}

interface ConfirmState extends Required<ConfirmOptions> {
  open: boolean;
  message: string;
}

let settle: ((value: boolean) => void) | null = null;

export const confirmState = $state<ConfirmState>({
  open: false,
  message: "",
  title: "Please confirm",
  confirmLabel: "Confirm",
  cancelLabel: "Cancel",
  danger: false,
});

/**
 * A promise-based replacement for `window.confirm` that renders the app's own
 * accessible dialog. The dialog lives once in the root layout.
 */
export function askConfirm(message: string, options: ConfirmOptions = {}): Promise<boolean> {
  settle?.(false);
  confirmState.message = message;
  confirmState.title = options.title ?? "Please confirm";
  confirmState.confirmLabel = options.confirmLabel ?? "Confirm";
  confirmState.cancelLabel = options.cancelLabel ?? "Cancel";
  confirmState.danger = options.danger ?? false;
  confirmState.open = true;
  return new Promise((resolve) => {
    settle = resolve;
  });
}

export function answerConfirm(value: boolean): void {
  confirmState.open = false;
  const resolve = settle;
  settle = null;
  resolve?.(value);
}
