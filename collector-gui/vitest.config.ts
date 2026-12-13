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
  // Svelte compiles .svelte.ts rune modules (store) too; Icons resolves
  // the ~icons/* imports inside mem2-ui components, mirroring vite.config.
  plugins: [svelte(), Icons({ compiler: "svelte" })],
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
