// Theme preference shared by the web app and the extension pages.
//
// A preference is what the user picked ("system" | "light" | "dark"); the
// resolved theme is what actually paints. "system" defers to the OS, which
// tokens.css also follows via prefers-color-scheme, so an OS flip repaints
// even before (or without) this module runs. This module only owns the
// <html data-theme> attribute and the matchMedia subscription — where the
// preference is persisted (localStorage, chrome.storage) is each app's own
// adapter, because the two platforms store differently.

export type ThemePreference = "system" | "light" | "dark";
export type ResolvedTheme = "light" | "dark";

export function isThemePreference(value: unknown): value is ThemePreference {
  return value === "system" || value === "light" || value === "dark";
}

/** The theme that paints for a preference under a given system theme. */
export function resolveTheme(preference: ThemePreference, system: ResolvedTheme): ResolvedTheme {
  return preference === "system" ? system : preference;
}

/**
 * The OS theme right now. With no OS preference either way, this reports
 * "dark" to match tokens.css, whose dark palette is the default.
 */
export function systemResolvedTheme(): ResolvedTheme {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return "dark";
  if (window.matchMedia("(prefers-color-scheme: dark)").matches) return "dark";
  if (window.matchMedia("(prefers-color-scheme: light)").matches) return "light";
  return "dark";
}

/** The preference recorded on <html data-theme>, or "system" when unset/invalid. */
export function themePreferenceFromDataset(): ThemePreference {
  if (typeof document === "undefined") return "system";
  const value = document.documentElement.dataset.theme;
  return isThemePreference(value) ? value : "system";
}

/**
 * Records the preference on <html> and returns the resolved theme. Setting
 * "system" is enough for tokens.css to follow the OS; explicit values win
 * over it.
 */
export function applyThemePreference(preference: ThemePreference): ResolvedTheme {
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = preference;
  }
  return resolveTheme(preference, systemResolvedTheme());
}
