import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { playwright } from "@vitest/browser-playwright";
import Icons from "unplugin-icons/vite";
import { defineConfig } from "vitest/config";

// Two projects, following the sveltest skill layout: real-browser component
// tests (`*.svelte.test.ts`, Chromium via Playwright) stay separate from
// Node-side unit tests (`*.test.ts`). Browsers come from the
// playwright-web-flake in the Nix devshell locally
// (PLAYWRIGHT_BROWSERS_PATH) and from `playwright install` in CI.
export default defineConfig({
  // Mirror collector-gui: Svelte compiles components and .svelte.ts rune
  // modules; Icons resolves the ~icons/* imports in some components.
  // Tailwind compiles tests/test.css (loaded via setupFiles below) so the
  // browser tests render with the hosts' utilities, not unstyled defaults.
  plugins: [svelte(), tailwindcss(), Icons({ compiler: "svelte" })],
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
          // Tests live in tests/, not src/lib: svelte-package has no
          // exclude option and would ship *.test.js files in dist/.
          include: ["tests/**/*.svelte.test.ts"],
          setupFiles: ["./tests/setup.ts"],
        },
      },
      {
        extends: true,
        test: {
          name: "server",
          environment: "node",
          include: ["tests/**/*.test.ts"],
          exclude: ["tests/**/*.svelte.test.ts"],
        },
      },
    ],
  },
});
