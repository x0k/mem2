import { defineConfig } from "@inlang/paraglide-js";

// Shared by the Vite plugin (scripts/build.mjs, popup/options entries
// only — the service worker stays framework- and i18n-free) and the CLI
// compile step (`pnpm run compile:i18n`, which typecheck runs first
// because the generated output is git-ignored).
//
// Locale detection: the chrome.storage-backed adapter in src/locale.ts is
// the persisted choice across popup/options; Paraglide's own localStorage
// mirror (shared extension origin) plus the browser's preferred language
// cover first detection. Switching uses setLocale(locale, { reload:
// false }) — the documented escape hatch for a fully client-rendered
// surface that owns its reactive shell — with the shared localeManager's
// $state driving re-renders (see src/locale.ts).
export default defineConfig({
  outdir: "./src/paraglide",
  emitTsDeclarations: true,
  strategy: ["localStorage", "preferredLanguage", "baseLocale"],
});
