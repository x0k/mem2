// Builds the extension into `dist/`: one self-contained script per entry, plus
// an extracted stylesheet for each page entry that imports CSS.
//
// Each entry is built separately so the MV3 service worker stays a single
// bundled file (no shared chunks, no imports at runtime). The popup and options
// entries are Svelte apps; the worker deliberately stays framework-free. The
// HTML and shared CSS are copied unchanged; scripts are compiled into
// `<entry>.js`, and any CSS imported by a page (Svelte component styles, library
// styles) is extracted into `<entry>.css` next to it. The manifest version comes
// from package.json, which Knope keeps in step with the server and SPA. A
// release build also receives `MEM2_EXTENSION_KEY` (base64 SPKI) so the zip and
// the signed CRX share one extension id.

import { copyFile, cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { build } from "vite";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = resolve(root, "dist");
const entries = ["background", "popup", "options"];
const svelteEntries = new Set(["popup", "options"]);
const staticFiles = ["popup.html", "options.html", "style.css"];

await rm(dist, { recursive: true, force: true });
await mkdir(dist, { recursive: true });

for (const entry of entries) {
  await build({
    root,
    configFile: false,
    logLevel: "warn",
    // Vite does not replace process.env.NODE_ENV in library mode, and
    // @xyflow/svelte reads it at runtime, so the options page would throw
    // "process is not defined" in the browser. The extension is not a library
    // for other bundlers; pin the value to the production branch.
    define: {
      "process.env.NODE_ENV": JSON.stringify("production"),
    },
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
        // Vite would otherwise name the emitted CSS after the package, so the
        // popup and options builds would overwrite each other. Keep one
        // stylesheet next to each page instead.
        cssFileName: entry,
      },
    },
  });
}

for (const file of staticFiles) {
  await copyFile(resolve(root, "src", file), resolve(dist, file));
}

// The toolbar icon is the docs favicon plus a small status dot. The manifest
// names the base variants; the worker swaps in the others per tab.
await cp(resolve(root, "src", "icons"), resolve(dist, "icons"), {
  recursive: true,
});

const manifest = JSON.parse(await readFile(resolve(root, "src", "manifest.json"), "utf8"));
const { version } = JSON.parse(await readFile(resolve(root, "package.json"), "utf8"));
// Chrome accepts 1-4 dot-separated integers and rejects SemVer pre-release
// suffixes, so a pre-release build uses its base version in the manifest.
manifest.version = version.split(/[-+]/)[0];

// Pinning the public key gives the unpacked zip and the signed CRX the same
// extension id, so storage and permissions survive switching install methods.
// Local builds leave it out and keep Chrome's path-derived id.
const key = process.env.MEM2_EXTENSION_KEY?.trim();
if (key) {
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(key)) {
    throw new Error("MEM2_EXTENSION_KEY must be the base64 SPKI public key");
  }
  manifest.key = key;
}

await writeFile(resolve(dist, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);

console.log(`built ${dist}`);
