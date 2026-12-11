// Extension persistence for the shared theme manager (mem2-ui).
//
// browser.storage.local is per browser profile and asynchronous, so the
// popup/options entries await themeManager.init() before mounting. The
// preference is its own key rather than part of Settings: it is a
// per-profile display choice like autoSync (deliberately local-only, never
// in the server backup), and keeping it separate lets the entries read it
// without pulling the whole settings module (and its wasm) into the popup.
import { isThemePreference, type ThemePreference } from "mem2-ui/theme.js";
import type { ThemeAdapter } from "mem2-ui/theme.svelte.js";

export const THEME_KEY = "mem2.theme";

export const extensionThemeAdapter: ThemeAdapter = {
  async load(): Promise<ThemePreference> {
    try {
      const stored = await browser.storage.local.get(THEME_KEY);
      const value = stored[THEME_KEY];
      return isThemePreference(value) ? value : "system";
    } catch {
      return "system";
    }
  },
  async save(preference: ThemePreference): Promise<void> {
    try {
      await browser.storage.local.set({ [THEME_KEY]: preference });
    } catch {
      // A failed write leaves the applied theme session-only.
    }
  },
  subscribe(onPreference: (preference: ThemePreference) => void): () => void {
    const handler = (changes: Record<string, chrome.storage.StorageChange>, area: string): void => {
      if (area !== "local") return;
      const value = changes[THEME_KEY]?.newValue;
      if (isThemePreference(value)) onPreference(value);
    };
    try {
      browser.storage.onChanged.addListener(handler);
      return () => browser.storage.onChanged.removeListener(handler);
    } catch {
      return () => {};
    }
  },
};
