import { defineConfig } from "@inlang/paraglide-js";

// Shared by the Vite plugin (vite.config.ts) and the CLI compile step
// (`pnpm run compile:i18n`, which check/test run first because the
// generated output is git-ignored). The collector GUI is a Tauri SPA —
// no SSR, no server, no localized URLs — so the locale comes from the
// stored preference (localStorage PARAGLIDE_LOCALE), then the webview's
// preferred language, then the base locale. Unlike the web app there is
// no cookie strategy (no server to round-trip with) and no document
// reload on switch: src/lib/locale.ts installs a reactive
// overwriteGetLocale over the shared localeManager (the extension's
// approach), so flipping the language re-renders in place and never
// loses unsaved Settings/YAML edits. The inline script in app.html
// stamps <html lang> from the same sources before first paint.
export default defineConfig({
  outdir: "./src/lib/paraglide",
  emitTsDeclarations: true,
  strategy: ["localStorage", "preferredLanguage", "baseLocale"],
});
