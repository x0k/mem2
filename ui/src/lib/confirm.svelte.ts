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

// Empty fields fall back to the defaults ConfirmDialog is mounted with
// (host-localized), so this module needs no copy of its own.
export const confirmState = $state<ConfirmState>({
  open: false,
  message: "",
  title: "",
  confirmLabel: "",
  cancelLabel: "",
  danger: false,
});

let settle: ((value: boolean) => void) | null = null;

/**
 * A promise-based replacement for `window.confirm` that renders the app's
 * own accessible dialog. The dialog lives once in the root layout
 * (`ConfirmDialog` with host-localized defaults).
 */
export function askConfirm(message: string, options: ConfirmOptions = {}): Promise<boolean> {
  settle?.(false);
  confirmState.message = message;
  confirmState.title = options.title ?? "";
  confirmState.confirmLabel = options.confirmLabel ?? "";
  confirmState.cancelLabel = options.cancelLabel ?? "";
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
