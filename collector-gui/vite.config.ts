import { fileURLToPath } from "node:url";

import { paraglideVitePlugin } from "@inlang/paraglide-js";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import { defineConfig, type Plugin } from "vite";

// Tauri dev expects a fixed port (1420) and the Rust watcher to stay out
// of the frontend's way; see the create-tauri-app SvelteKit template.
const host = process.env.TAURI_DEV_HOST;

// Browser-only dev (`pnpm run dev:browser`): substitute the mock
// backend for the real one at bundle time. A pre-resolver swaps every
// `#lib/tauri` import (the specifier the codebase actually uses now —
// the old alias regex only matched relative specifiers, so the mock
// silently never engaged) to tauri-mock.ts — except the mock's own
// imports of the real module (values like defaultConfig), which must
// keep resolving to tauri.ts. TypeScript still resolves those imports
// to tauri.ts (the real signatures), so types never change — only the
// module the bundler loads does.
const useMockBackend = process.env.VITE_BROWSER_MOCK === "1";
const mockTauriPath = fileURLToPath(new URL("./src/lib/tauri-mock.ts", import.meta.url));
const mockTauriPlugin: Plugin = {
  name: "mem2-mock-tauri",
  enforce: "pre",
  resolveId(id: string, importer?: string) {
    if (useMockBackend && id === "#lib/tauri" && !importer?.endsWith("tauri-mock.ts")) {
      return mockTauriPath;
    }
  },
};

export default defineConfig({
  clearScreen: false,
  plugins: [
    // Compiler options (outdir, strategy) live in
    // project.inlang/paraglide.config.mjs, shared with the CLI compile
    // step that check/test run before typechecking.
    paraglideVitePlugin({ project: "./project.inlang" }),
    mockTauriPlugin,
    tailwindcss(),
    // Icons are compiled on demand from the installed iconify JSON set,
    // so page bundles stay self-contained (no runtime icon font).
    Icons({ compiler: "svelte" }),
    sveltekit({
      adapter: adapter({
        pages: "dist",
        assets: "dist",
        fallback: "index.html",
      }),
    }),
  ],
  server: {
    fs: {
      // mem2-ui is a workspace sibling package resolved to
      // `<repo-root>/ui/dist`, which is outside this package's root;
      // allow the workspace root so the dev server can serve it.
      allow: [fileURLToPath(new URL("../..", import.meta.url))],
    },
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
