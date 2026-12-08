import { defineConfig } from "vitest/config";

export default defineConfig({
  // `urlcanon.wasm?inline` is read as an asset so the bytes can be compiled
  // synchronously; Vite's async wasm module form cannot run in a service worker.
  assetsInclude: ["**/*.wasm"],
  test: {
    environment: "node",
    include: ["test/**/*.test.ts"],
  },
});
