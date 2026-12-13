// Collector GUI persistence for the shared theme manager
// (mem2-ui/theme.svelte.ts). localStorage is synchronous in the Tauri
// webview, unlike the extension's chrome.storage. The inline script in
// app.html reads the same key before first paint; keep the two in sync.
import { isThemePreference } from "mem2-ui/theme.js";
import type { ThemeAdapter } from "mem2-ui/theme.svelte.js";

export const THEME_STORAGE_KEY = "mem2-theme";

export const themeAdapter: ThemeAdapter = {
  load: () => {
    try {
      const value = window.localStorage.getItem(THEME_STORAGE_KEY);
      return isThemePreference(value) ? value : "system";
    } catch {
      return "system";
    }
  },
  save: (preference) => {
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, preference);
    } catch {
      // Private-mode storage failures leave the applied theme session-only.
    }
  },
  subscribe: (onPreference) => {
    const handler = (event: StorageEvent): void => {
      if (event.key !== THEME_STORAGE_KEY) return;
      onPreference(isThemePreference(event.newValue) ? event.newValue : "system");
    };
    window.addEventListener("storage", handler);
    return () => window.removeEventListener("storage", handler);
  },
};
