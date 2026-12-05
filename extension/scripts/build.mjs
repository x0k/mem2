// Builds the extension into `dist/`, one self-contained file per entry.
//
// Each entry is built separately so the MV3 service worker stays a single
// bundled file (no shared chunks, no imports at runtime). The popup and options
// entries are Svelte apps; the worker deliberately stays framework-free. The
// HTML, CSS and manifest are copied unchanged; only the scripts are compiled.

import { copyFile, mkdir, rm } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { build } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = resolve(root, "dist");
const entries = ["background", "popup", "options"];
const svelteEntries = new Set(["popup", "options"]);
const staticFiles = ["manifest.json", "popup.html", "options.html", "style.css"];

await rm(dist, { recursive: true, force: true });
await mkdir(dist, { recursive: true });

for (const entry of entries) {
  await build({
    root,
    configFile: false,
    logLevel: "warn",
    plugins: svelteEntries.has(entry)
      ? [svelte({ configFile: resolve(root, "svelte.config.js") })]
      : [],
    build: {
      outDir: dist,
      emptyOutDir: false,
      target: "chrome120",
      minify: false,
      sourcemap: false,
      lib: {
        entry: resolve(root, "src", `${entry}.ts`),
        formats: ["es"],
        fileName: () => `${entry}.js`,
      },
    },
  });
}

for (const file of staticFiles) {
  await copyFile(resolve(root, "src", file), resolve(dist, file));
}

console.log(`built ${dist}`);
