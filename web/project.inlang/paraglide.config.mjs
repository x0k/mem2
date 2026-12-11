import { defineConfig } from "@inlang/paraglide-js";

// Shared by the Vite plugin (vite.config.ts) and the CLI compile step
// (`pnpm run compile:i18n`, which check/test run first because the
// generated output is git-ignored). The app is a client-rendered SPA
// embedded in the Rust binary — no SSR, no per-request rendering, no
// localized URLs — so the locale comes from the stored preference
// (localStorage, mirrored to a cookie by setLocale), then the browser's
// preferred language, then the base locale. `setLocale()` therefore
// reloads the same URL in the new locale; the inline script in app.html
// stamps <html lang> from the same sources before first paint.
export default defineConfig({
  outdir: "./src/lib/paraglide",
  emitTsDeclarations: true,
  strategy: ["localStorage", "cookie", "preferredLanguage", "baseLocale"],
});
