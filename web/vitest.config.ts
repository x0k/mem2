import { defineConfig } from "vitest/config";

export default defineConfig({
  // `urlcanon.wasm?inline` (from mem2-ui) is read as an asset so the bytes
  // can be compiled synchronously in tests as in the extension worker.
  assetsInclude: ["**/*.wasm"],
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
