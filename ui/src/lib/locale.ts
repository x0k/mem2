// Language preference shared by the web app and the extension pages.
//
// The locale itself is what the user picked ("en" | "ru"); each host app
// owns translating its own strings (Paraglide messages in both apps). This
// module only carries the state and the few strings the shared ui
// components (and toast callers, for the dismiss label) render
// themselves (theme names, the language control), plus stamping
// <html lang> so assistive tech and
// CSS see the active language. Where the preference is persisted
// (Paraglide's localStorage strategy in the web app, chrome.storage in the
// extension) is each app's adapter, because the two platforms store
// differently — same split as theme.ts.

export type AppLocale = "en" | "ru";

export const APP_LOCALES: readonly AppLocale[] = ["en", "ru"] as const;

export function isAppLocale(value: unknown): value is AppLocale {
  return value === "en" || value === "ru";
}

/** The locale a BCP-47 tag resolves to (exact, then language subtag), or undefined. */
export function localeFromTag(tag: unknown): AppLocale | undefined {
  if (typeof tag !== "string") return undefined;
  const lower = tag.trim().toLowerCase();
  if (isAppLocale(lower)) return lower;
  const language = lower.split("-")[0];
  return isAppLocale(language) ? language : undefined;
}

/** The language recorded on <html lang>, or "en" when unset/invalid. */
export function localeFromDocument(): AppLocale {
  if (typeof document === "undefined") return "en";
  return localeFromTag(document.documentElement.lang) ?? "en";
}

/** Records the locale (and direction) on <html>; en/ru are both LTR today. */
export function applyLocale(locale: AppLocale): void {
  if (typeof document !== "undefined") {
    document.documentElement.lang = locale;
    document.documentElement.dir = "ltr";
  }
}

/**
 * Strings rendered by the shared ui components themselves. Host-app copy
 * lives in each app's Paraglide catalog; keeping these here lets
 * ThemeToggle, LanguageToggle, Spinner and toast callers (the dismiss
 * label) localize without
 * importing an app's generated messages into the package.
 */
const UI_STRINGS = {
  en: {
    themeSystem: "System",
    themeLight: "Light",
    themeDark: "Dark",
    themeLabel: "Theme",
    languageLabel: "Language",
    dismiss: "Dismiss",
    loading: "Loading",
    // Page-injected highlighter toolbar (extension): the worker resolves
    // these and passes them into the serialized page function as args.
    highlightSave: "Save to mem2",
    highlightClear: "Clear",
    highlightCancel: "Cancel",
    highlightSaving: "Saving…",
    highlightSelectFirst: "Select some text first.",
    highlightSaveFailed: "Save failed.",
    highlightSavedToOutbox: "Saved to the outbox.",
    highlightCountOne: "{count} highlight",
    highlightCountOther: "{count} highlights",
    highlightCountFew: "{count} highlights",
    highlightCountMany: "{count} highlights",
    highlightSavedOne: "Saved {count} highlight.",
    highlightSavedOther: "Saved {count} highlights.",
    highlightSavedFew: "Saved {count} highlights.",
    highlightSavedMany: "Saved {count} highlights.",
  },
  ru: {
    themeSystem: "Система",
    themeLight: "Светлая",
    themeDark: "Тёмная",
    themeLabel: "Тема",
    languageLabel: "Язык",
    dismiss: "Закрыть",
    loading: "Загрузка",
    highlightSave: "Сохранить в mem2",
    highlightClear: "Очистить",
    highlightCancel: "Отменить",
    highlightSaving: "Сохранение…",
    highlightSelectFirst: "Сначала выделите текст.",
    highlightSaveFailed: "Не удалось сохранить.",
    highlightSavedToOutbox: "Сохранено в очередь отправки.",
    highlightCountOne: "{count} выделение",
    highlightCountOther: "{count} выделения",
    highlightCountFew: "{count} выделения",
    highlightCountMany: "{count} выделений",
    highlightSavedOne: "Сохранено {count} выделение.",
    highlightSavedOther: "Сохранено {count} выделения.",
    highlightSavedFew: "Сохранено {count} выделения.",
    highlightSavedMany: "Сохранено {count} выделений.",
  },
} as const;

export type UiStringKey = keyof (typeof UI_STRINGS)["en"];

export function uiString(locale: AppLocale, key: UiStringKey): string {
  return UI_STRINGS[locale][key];
}

/** The resolved-theme word for the ThemeToggle's "system" tooltip. */
export function uiThemeName(locale: AppLocale, theme: "light" | "dark"): string {
  return uiString(locale, theme === "light" ? "themeLight" : "themeDark");
}
