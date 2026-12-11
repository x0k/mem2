// Extension persistence for the shared locale manager (mem2-ui).
//
// The locale is a per-profile display choice, like the theme: its own
// browser.storage.local key ("mem2.lang"), deliberately NOT part of
// Settings (it is never in the server backup), so popup and options share
// it and read it without pulling the whole settings module (and its wasm)
// into the popup.
//
// Paraglide publishes the locale to message functions. Switching here is
// reactively driven, per the Paraglide "stay on the current document"
// guidance for fully client-rendered extension pages:
//   1. load() first resolves the locale the normal way — the stored
//      browser.storage value wins, otherwise Paraglide's strategies
//      (its localStorage mirror from a previous session, then the
//      browser's preferred language) detect it.
//   2. load() then installs overwriteGetLocale() reading the shared
//      localeManager's $state. From that moment every m.*() call inside a
//      Svelte template/derived tracks the manager's locale, so flipping
//      it re-renders all localized text in place. This must happen after
//      detection, or getLocale() would just echo the <html lang> default.
//   3. save() awaits Paraglide's setLocale(locale, { reload: false })
//      (no document navigation exists in an extension page; the strategy
//      writes are synchronous localStorage writes) BEFORE the manager
//      flips its state, so the render it triggers already sees the new
//      locale from getLocale().
import { isAppLocale, type AppLocale } from "mem2-ui/locale.js";
import type { LocaleAdapter } from "mem2-ui/locale.svelte.js";
import { localeManager } from "mem2-ui/locale.svelte.js";

import { getLocale, overwriteGetLocale, setLocale } from "./paraglide/runtime.js";

export const LOCALE_KEY = "mem2.lang";

let installed = false;

function installReactiveGetLocale(): void {
  if (installed) return;
  installed = true;
  overwriteGetLocale(() => localeManager.locale);
}

async function storedLocale(): Promise<AppLocale | null> {
  try {
    const stored = await browser.storage.local.get(LOCALE_KEY);
    const value = stored[LOCALE_KEY];
    return isAppLocale(value) ? value : null;
  } catch {
    return null;
  }
}

export const extensionLocaleAdapter: LocaleAdapter = {
  async load(): Promise<AppLocale> {
    const stored = await storedLocale();
    const detected = stored ?? getLocale();
    // From here on message functions read the manager's reactive state.
    installReactiveGetLocale();
    if (detected !== getLocale()) {
      await setLocale(detected, { reload: false });
    }
    return detected;
  },
  async save(locale: AppLocale): Promise<void> {
    try {
      await browser.storage.local.set({ [LOCALE_KEY]: locale });
    } catch {
      // A failed write leaves the applied locale session-only (mirrored
      // into Paraglide's localStorage below either way).
    }
    await setLocale(locale, { reload: false });
  },
  subscribe(onLocale: (locale: AppLocale) => void): () => void {
    const handler = (changes: Record<string, chrome.storage.StorageChange>, area: string): void => {
      if (area !== "local") return;
      const value = changes[LOCALE_KEY]?.newValue;
      if (isAppLocale(value)) onLocale(value);
    };
    try {
      browser.storage.onChanged.addListener(handler);
      return () => browser.storage.onChanged.removeListener(handler);
    } catch {
      return () => {};
    }
  },
};
