// Reactive locale state shared by the web app and the extension pages.
//
// One manager per app bundle, mirroring theme.svelte.ts: it owns the
// locale ($state) and stamps <html lang> via applyLocale. Persistence is
// injected per app because the platforms differ — the web app delegates to
// Paraglide (localStorage strategy, then a document reload is the web
// adapter's business), the extension delegates to chrome.storage plus
// Paraglide with reload disabled (the extension pages must re-render in
// place around a custom strategy; see extension/src/locale.ts).
//
// setLocale awaits the adapter's save BEFORE flipping the state when the
// adapter is asynchronous, so message functions that read Paraglide's
// locale at render time already see the new locale in the render this
// state change triggers. The web adapter's save reloads the document, so
// the await simply never settles there — the reload takes over.
import { applyLocale, isAppLocale, localeFromDocument, type AppLocale } from "./locale.js";

export interface LocaleAdapter {
  /** The stored locale; the detection fallback (Paraglide) when none was saved. */
  load: () => AppLocale | Promise<AppLocale>;
  /** Persist (and, for Paraglide hosts, publish) the choice. */
  save: (locale: AppLocale) => void | Promise<void>;
  /** Report locales changed elsewhere (another tab/context). */
  subscribe?: (onLocale: (locale: AppLocale) => void) => () => void;
}

export class LocaleManager {
  locale = $state<AppLocale>(localeFromDocument());

  #adapter: LocaleAdapter | null = null;
  #unsubscribe: (() => void) | null = null;

  /**
   * Loads the persisted locale and starts reporting external changes.
   * Never rejects: a broken store falls back to the locale already on
   * <html> (stamped pre-paint by each host), so a page entry can await
   * this before mounting without a failure path.
   */
  async init(adapter: LocaleAdapter): Promise<void> {
    this.#adapter = adapter;
    this.#unsubscribe?.();
    this.#unsubscribe = null;
    let locale = this.locale;
    try {
      const loaded = await adapter.load();
      if (isAppLocale(loaded)) locale = loaded;
    } catch {
      // Fall through with the document locale.
    }
    this.#applyExternal(locale);
    try {
      this.#unsubscribe =
        adapter.subscribe?.((next) => {
          if (isAppLocale(next)) this.#applyExternal(next);
        }) ?? null;
    } catch {
      this.#unsubscribe = null;
    }
  }

  /** User choice: persist first (awaited), then apply so renders see it. */
  async setLocale(next: AppLocale): Promise<void> {
    if (isAppLocale(next) && this.#adapter) {
      try {
        await this.#adapter.save(next);
      } catch {
        // Persistence is best-effort; on the web the reload still happens
        // inside the adapter, in the extension the applied locale stands
        // for this session.
      }
    }
    if (next === this.locale) return;
    this.locale = next;
    applyLocale(next);
  }

  #applyExternal(next: AppLocale): void {
    if (
      next === this.locale &&
      (typeof document === "undefined" || document.documentElement.lang === next)
    )
      return;
    this.locale = next;
    applyLocale(next);
  }
}

export const localeManager = new LocaleManager();
