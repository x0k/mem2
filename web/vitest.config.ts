import { svelte } from "@sveltejs/vite-plugin-svelte";
import { playwright } from "@vitest/browser-playwright";
import Icons from "unplugin-icons/vite";
import { defineConfig } from "vitest/config";

// Two projects (sveltest skill layout): real-browser component tests
// (`*.svelte.test.ts`, Chromium via Playwright) stay separate from the
// Node-side unit tests (`*.test.ts`). Browsers come from the
// playwright-web-flake in the Nix devshell locally
// (PLAYWRIGHT_BROWSERS_PATH) and from `playwright install` in CI.
export default defineConfig({
  // The browser project compiles .svelte files directly (not via SvelteKit);
  // Icons resolves ~icons/* imports inside mem2-ui components.
  plugins: [svelte(), Icons({ compiler: "svelte" })],
  // `urlcanon.wasm?inline` (from mem2-ui) is read as an asset so the bytes
  // can be compiled synchronously in tests as in the extension worker.
  assetsInclude: ["**/*.wasm"],
  test: {
    expect: { requireAssertions: true },
    projects: [
      {
        extends: true,
        test: {
          name: "client",
          browser: {
            enabled: true,
            provider: playwright(),
            instances: [{ browser: "chromium", headless: true }],
          },
          include: ["src/**/*.svelte.test.ts"],
        },
      },
      {
        extends: true,
        test: {
          name: "server",
          environment: "node",
          include: ["src/**/*.test.ts"],
          exclude: ["src/**/*.svelte.test.ts"],
        },
      },
    ],
  },
});
