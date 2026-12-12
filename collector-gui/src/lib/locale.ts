// Collector GUI persistence for the shared locale manager
// (mem2-ui/locale.svelte.ts), following the extension's reactive
// approach rather than the web app's reload: this is a long-lived
// desktop window whose Settings form and YAML editor hold unsaved
// edits a document reload would destroy.
//
//   1. load() detects the locale the normal Paraglide way (stored
//      PARAGLIDE_LOCALE, then the webview's preferred language — see
//      project.inlang/paraglide.config.mjs) and installs
//      overwriteGetLocale() reading the shared localeManager's $state.
//      From then on every m.*() call in a template/derived tracks the
//      manager, so flipping the language re-renders in place. This
//      must happen after detection, or getLocale() would just echo
//      the <html lang> default stamped by app.html.
//   2. save() awaits Paraglide's setLocale(locale, { reload: false })
//      (writes the localStorage strategy) BEFORE the manager flips
//      its state, so the render it triggers already sees the new
//      locale from getLocale().
//   3. subscribe() mirrors cross-tab `storage` events (browser dev
//      with two tabs) into the manager without writing back.
//
// The inline script in app.html reads the same PARAGLIDE_LOCALE key
// and preferred-language chain before first paint to stamp <html
// lang>; keep the two in sync. No cookie strategy: there is no server
// for the Tauri webview to round-trip a locale cookie with.
import { isAppLocale } from "mem2-ui/locale.js";
import type { LocaleAdapter } from "mem2-ui/locale.svelte.js";
import { localeManager } from "mem2-ui/locale.svelte.js";

import { getLocale, overwriteGetLocale, setLocale } from "#lib/paraglide/runtime.js";

export const LOCALE_STORAGE_KEY = "PARAGLIDE_LOCALE";

let installed = false;

function installReactiveGetLocale(): void {
  if (installed) return;
  installed = true;
  overwriteGetLocale(() => localeManager.locale);
}

export const localeAdapter: LocaleAdapter = {
  load: () => {
    const detected = getLocale();
    installReactiveGetLocale();
    return detected;
  },
  save: async (locale) => {
    await setLocale(locale, { reload: false });
  },
  subscribe: (onLocale) => {
    if (typeof window === "undefined") return () => {};
    const handler = (event: StorageEvent): void => {
      if (event.key !== LOCALE_STORAGE_KEY) return;
      if (isAppLocale(event.newValue)) onLocale(event.newValue);
    };
    window.addEventListener("storage", handler);
    return () => window.removeEventListener("storage", handler);
  },
};
