import { fileURLToPath } from "node:url";

import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import { defineConfig } from "vite";

// Tauri dev expects a fixed port (1420) and the Rust watcher to stay out
// of the frontend's way; see the create-tauri-app SvelteKit template.
const host = process.env.TAURI_DEV_HOST;

// Browser-only dev (`pnpm run dev:browser`): substitute the mock
// backend for the real one at bundle time by aliasing every
// `.../tauri` import specifier to tauri-mock.ts. TypeScript still
// resolves those imports to tauri.ts (the real signatures), so types
// never change — only the module the bundler loads does.
const useMockBackend = process.env.VITE_BROWSER_MOCK === "1";

export default defineConfig({
  clearScreen: false,
  plugins: [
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
  resolve: {
    alias: useMockBackend
      ? [
          {
            find: /^(\.\.\/)+lib\/tauri$|^\.\.\/tauri$|^\.\/tauri$/,
            replacement: fileURLToPath(new URL("./src/lib/tauri-mock.ts", import.meta.url)),
          },
        ]
      : [],
  },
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
