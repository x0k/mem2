import { m } from "#lib/paraglide/messages.js";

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
  title: m.confirm_default_title(),
  confirmLabel: m.confirm_default_label(),
  cancelLabel: m.confirm_default_cancel(),
  danger: false,
});

/**
 * A promise-based replacement for `window.confirm` that renders the app's own
 * accessible dialog. The dialog lives once in the root layout.
 */
export function askConfirm(message: string, options: ConfirmOptions = {}): Promise<boolean> {
  settle?.(false);
  confirmState.message = message;
  confirmState.title = options.title ?? m.confirm_default_title();
  confirmState.confirmLabel = options.confirmLabel ?? m.confirm_default_label();
  confirmState.cancelLabel = options.cancelLabel ?? m.confirm_default_cancel();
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
