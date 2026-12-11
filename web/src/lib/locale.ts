import type { AppLocale } from "mem2-ui/locale.js";
import type { LocaleAdapter } from "mem2-ui/locale.svelte.js";

// Web persistence for the shared locale manager (mem2-ui/locale.svelte.ts).
//
// Paraglide owns the choice: its localStorage strategy (mirrored to a
// cookie) is the store, with the browser's preferred language as the
// first-visit fallback — see project.inlang/paraglide.config.mjs. This
// adapter only bridges that to the shared manager so the ui components
// (LanguageToggle, ThemeToggle) render in the active locale. The inline
// script in app.html reads the same PARAGLIDE_LOCALE key before first
// paint to stamp <html lang>; keep the two in sync.
//
// Saving goes through Paraglide's setLocale() with its default document
// reload: the new document renders entirely in the new locale, which is
// what a client-rendered SPA wants (no reactive locale plumbing).
import { getLocale, setLocale } from "#lib/paraglide/runtime.js";

export const localeAdapter: LocaleAdapter = {
  load: () => getLocale(),
  save: (locale: AppLocale) => {
    void setLocale(locale);
  },
};
