import { svelte } from "@sveltejs/vite-plugin-svelte";
import Icons from "unplugin-icons/vite";
import { defineConfig } from "vitest/config";

export default defineConfig({
  // Svelte compiles .svelte.ts rune modules (store) too; Icons resolves
  // the ~icons/* imports inside mem2-ui components, mirroring vite.config.
  plugins: [svelte(), Icons({ compiler: "svelte" })],
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
