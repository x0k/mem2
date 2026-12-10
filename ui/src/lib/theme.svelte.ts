// Reactive theme state shared by the web app and the extension pages.
//
// One manager per app bundle: it owns the preference ($state), derives the
// resolved theme from the OS preference (MediaQuery from svelte/reactivity,
// which is itself built on createSubscriber), and stamps the preference on
// <html data-theme> for tokens.css. Painting never waits for this module —
// before it runs, CSS alone follows the OS via prefers-color-scheme — the
// manager only drives the controls and the explicit choices.
//
// Persistence is injected per app because the platforms differ: localStorage
// (web) reads synchronously, chrome.storage.local (extension) does not. The
// preference is stored verbatim, "system" included, so the choice survives
// reloads and an OS flip later still takes effect under "system". Changes
// coming from another tab/context arrive through `subscribe` and are applied
// without writing back.
import { MediaQuery } from "svelte/reactivity";

import {
  applyThemePreference,
  isThemePreference,
  resolveTheme,
  themePreferenceFromDataset,
  type ResolvedTheme,
  type ThemePreference,
} from "./theme.js";

export interface ThemeAdapter {
  /** The stored preference; "system" when none was ever saved. */
  load: () => ThemePreference | Promise<ThemePreference>;
  save: (preference: ThemePreference) => void | Promise<void>;
  /** Report preferences changed elsewhere (another tab/context). */
  subscribe?: (onPreference: (preference: ThemePreference) => void) => () => void;
}

export class ThemeManager {
  preference = $state<ThemePreference>(themePreferenceFromDataset());

  readonly #darkQuery = new MediaQuery("(prefers-color-scheme: dark)");
  readonly #lightQuery = new MediaQuery("(prefers-color-scheme: light)");
  #adapter: ThemeAdapter | null = null;
  #unsubscribe: (() => void) | null = null;

  /** The OS theme, or "dark" when the OS expresses no preference (the tokens.css default). */
  systemTheme = $derived<ResolvedTheme>(
    this.#darkQuery.current ? "dark" : this.#lightQuery.current ? "light" : "dark",
  );
  resolvedTheme = $derived(resolveTheme(this.preference, this.systemTheme));
  isDark = $derived(this.resolvedTheme === "dark");

  /**
   * Loads the persisted preference and starts reporting external changes.
   * Never rejects: a broken store falls back to "system" so a page entry can
   * await this before mounting without a failure path.
   */
  async init(adapter: ThemeAdapter): Promise<void> {
    this.#adapter = adapter;
    this.#unsubscribe?.();
    this.#unsubscribe = null;
    let preference: ThemePreference = "system";
    try {
      const loaded = await adapter.load();
      if (isThemePreference(loaded)) preference = loaded;
    } catch {
      // Fall through with "system": CSS follows the OS until a choice is saved.
    }
    this.#applyExternal(preference);
    try {
      this.#unsubscribe =
        adapter.subscribe?.((next) => {
          if (isThemePreference(next)) this.#applyExternal(next);
        }) ?? null;
    } catch {
      this.#unsubscribe = null;
    }
  }

  /** User choice: apply now and persist. */
  setPreference(next: ThemePreference): void {
    this.preference = next;
    applyThemePreference(next);
    try {
      void this.#adapter?.save(next);
    } catch {
      // Persistence is best-effort; the applied theme stands for this session.
    }
  }

  #applyExternal(next: ThemePreference): void {
    if (
      next === this.preference &&
      (typeof document === "undefined" || document.documentElement.dataset.theme === next)
    )
      return;
    this.preference = next;
    applyThemePreference(next);
  }
}

export const themeManager = new ThemeManager();
