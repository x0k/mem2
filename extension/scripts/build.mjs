// Builds the extension for Chromium (`dist/`) and Firefox (`dist-firefox/`)
// from one source tree: one self-contained script per entry, plus an
// extracted stylesheet for each page entry that imports CSS. The JS/CSS
// bundles are identical across targets - only the manifest differs (Chromium
// background service worker + CSP + signing key vs Firefox background event
// page + Gecko settings; see `writeManifest`), so a both-target build compiles
// once and mirrors the Chromium output with the Firefox manifest swapped in.
// `--target=chrome|firefox` builds just one; `--watch` always watches a single
// target (Chromium unless `--target=firefox` says otherwise).
//
// Each entry is built separately so the background script stays a single
// bundled file (no shared chunks, no imports at runtime) in both its
// service-worker and event-page forms. The popup and options entries are
// Svelte apps; the worker deliberately stays framework-free. The HTML and
// shared CSS are copied unchanged; scripts are compiled into `<entry>.js`, and
// any CSS imported by a page (Svelte component styles, library styles) is
// extracted into `<entry>.css` next to it. The manifest version comes from
// package.json, which Knope keeps in step with the server and SPA. A release
// build also receives `MEM2_EXTENSION_KEY` (base64 SPKI) so the zip and the
// signed CRX share one extension id; the Firefox manifest drops the key.

import { watch } from "node:fs";
import { copyFile, cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { paraglideVitePlugin } from "@inlang/paraglide-js";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import Icons from "unplugin-icons/vite";
import { build } from "vite";

import { buildUrlcanon } from "./build-urlcanon.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(root, "..");
const dist = resolve(root, "dist");
const firefoxDist = resolve(root, "dist-firefox");
// The Gecko id is permanent once shipped (AMO signing and Firefox's own
// storage partition key off it), so it lives here rather than in the shared
// manifest template. Firefox 128 is the floor: `scripting.executeScript`
// with injected funcs and `storage.session` both landed there.
const GECKO_ID = "mem2-capture@x0k.github.io";
const FIREFOX_MIN_VERSION = "128.0";
const urlcanonDir = resolve(repo, "urlcanon");
const urlcanonManifests = [resolve(repo, "Cargo.toml"), resolve(repo, "Cargo.lock")];
const entries = ["background", "popup", "options"];
const svelteEntries = new Set(["popup", "options"]);
const staticFiles = ["popup.html", "options.html", "style.css"];
// `--watch` rebuilds the entries when a source file changes and keeps the
// process alive. Chrome still has to reload the extension itself: see
// extension/README.md.
const watching = process.argv.includes("--watch");
// A development build is marked with a `[dev]` title prefix so it cannot be
// confused with an installed release when both are loaded. `--watch` (the
// `dev` script) implies it; `--dev` marks a one-off build.
const dev = watching || process.argv.includes("--dev");

// Which browser package(s) to emit. Default is both; `--watch` narrows to one
// because Vite watch rebuilds stream into a single outDir.
const targetArg = process.argv
  .find((arg) => arg.startsWith("--target="))
  ?.slice("--target=".length);
if (targetArg !== undefined && !["chrome", "firefox", "both"].includes(targetArg)) {
  throw new Error(`--target must be chrome, firefox or both (got ${targetArg})`);
}
let targets = targetArg === "both" || targetArg === undefined ? ["chrome", "firefox"] : [targetArg];
if (watching && targets.length > 1) {
  targets = ["chrome"];
  console.warn("watch mode builds Chromium only; pass --target=firefox to watch dist-firefox");
}
const outDirFor = (target) => (target === "firefox" ? firefoxDist : dist);
const buildDir = outDirFor(targets[0]);

// Vite inlines `urlcanon.wasm` as a data URL but does not watch it, so a crate
// rebuild would leave the worker with the old bytes. Add it as a watch
// dependency of the entry that imports it.
const watchUrlcanonWasm = {
  name: "mem2-watch-urlcanon",
  buildStart() {
    this.addWatchFile(resolve(root, "../ui/src/lib/urlcanon.wasm"));
  },
};

// `ui/src/lib/urlcanon.wasm` is generated from the `urlcanon` crate (and
// committed there for the web app), so every bundle that inlines it must
// compile it first. Cargo is incremental, so a rebuild with no crate
// changes is cheap.
buildUrlcanon();

await rm(buildDir, { recursive: true, force: true });
await mkdir(buildDir, { recursive: true });

for (const entry of entries) {
  await build({
    root,
    configFile: false,
    logLevel: watching ? "info" : "warn",
    // Vite does not replace process.env.NODE_ENV in library mode, and
    // @xyflow/svelte reads it at runtime, so the options page would throw
    // "process is not defined" in the browser. The extension is not a library
    // for other bundlers; pin the value to the production branch.
    define: {
      "process.env.NODE_ENV": JSON.stringify("production"),
      // Lets the worker prefix its toolbar tooltip the same way as the
      // manifest. Tests do not define it, so they see the release name.
      __MEM2_DEV__: JSON.stringify(dev),
    },
    plugins: [
      ...(svelteEntries.has(entry)
        ? [
            // Paraglide compiles messages/*.json to src/paraglide for the
            // page bundles only; the worker never imports locale text.
            // Options live in project.inlang/paraglide.config.mjs.
            paraglideVitePlugin({ project: "./project.inlang" }),
            svelte({ configFile: resolve(root, "svelte.config.js") }),
            // Icons are compiled on demand from the installed iconify JSON set,
            // so the page bundles stay self-contained (no runtime icon font).
            Icons({ compiler: "svelte" }),
            // The shared mem2-ui components use Tailwind utilities; the
            // `mem2-ui/theme.css` import in each page entry generates them
            // (its @source points at ui/src/lib) into popup.css/options.css.
            tailwindcss(),
          ]
        : []),
      ...(watching && entry === "background" ? [watchUrlcanonWasm] : []),
    ],
    // `urlcanon.wasm?inline` must be treated as an asset so Vite hands back the
    // bytes as a data URL; the default wasm handling is the async module form.
    assetsInclude: ["**/*.wasm"],
    build: {
      outDir: buildDir,
      emptyOutDir: false,
      watch: watching ? {} : null,
      // The lowest common denominator of the two targets (Chrome 120 /
      // Firefox 128): one bundle serves both background models.
      target: ["chrome120", "firefox128"],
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

function devTitle(title) {
  return dev ? `[dev] ${title}` : title;
}

/// The per-target manifest. `src/manifest.json` is the shared template (the
/// fields both browsers agree on); everything they disagree on is it below:
/// Chromium runs the background bundle as an MV3 service worker under the
/// extension CSP (which also enables the inlined urlcanon wasm), Firefox runs
/// the same bundle as an event page (`background.scripts`, MV3 default
/// non-persistent) with its default CSP - its loader has no background
/// service workers, and MDN's cross-browser pattern is exactly this split.
async function writeManifest(target, dir) {
  const manifest = JSON.parse(await readFile(resolve(root, "src", "manifest.json"), "utf8"));
  const { version } = JSON.parse(await readFile(resolve(root, "package.json"), "utf8"));
  // The toolbar tooltip also uses `default_title`, so it needs the prefix too.
  manifest.name = devTitle(manifest.name);
  if (manifest.action?.default_title) {
    manifest.action.default_title = devTitle(manifest.action.default_title);
  }
  // Chrome accepts 1-4 dot-separated integers and rejects SemVer pre-release
  // suffixes, so a pre-release build uses its base version in the manifest.
  // Firefox accepts the same shape for its version field.
  manifest.version = version.split(/[-+]/)[0];

  if (target === "firefox") {
    manifest.background = { scripts: ["background.js"], type: "module" };
    delete manifest.content_security_policy;
    // `key` pins a Chromium extension id; Firefox derives identity from the
    // Gecko id (and AMO signing), so the Chromium key must not leak in.
    delete manifest.key;
    manifest.browser_specific_settings = {
      gecko: { id: GECKO_ID, strict_min_version: FIREFOX_MIN_VERSION },
    };
  } else {
    // Chrome 148 ships the promise-style `browser` namespace the code uses
    // unconditionally (Firefox always had it; see src/globals.d.ts), so the
    // floor is stated in the manifest instead of guarded at runtime.
    manifest.minimum_chrome_version = "148";
    manifest.background = { service_worker: "background.js", type: "module" };
    manifest.content_security_policy = {
      extension_pages: "script-src 'self' 'wasm-unsafe-eval'; object-src 'self'",
    };
    delete manifest.browser_specific_settings;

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
  }

  await writeFile(resolve(dir, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
}

async function copyStatic(target, dir) {
  for (const file of staticFiles) {
    if (dev && file.endsWith(".html")) {
      // Prefix the tab title so a development options/popup page is obvious too.
      const html = await readFile(resolve(root, "src", file), "utf8");
      await writeFile(
        resolve(dir, file),
        html.replace(/<title>(.*?)<\/title>/, (_, title) => `<title>${devTitle(title)}</title>`),
      );
    } else {
      await copyFile(resolve(root, "src", file), resolve(dir, file));
    }
  }

  // The shared design tokens ship next to style.css so both the copied
  // stylesheet's --mem2-* aliases and the shared components resolve.
  await copyFile(resolve(repo, "ui/src/lib/tokens.css"), resolve(dir, "tokens.css"));

  // The toolbar icon is the docs favicon plus a small status dot. The manifest
  // names the base variants; the worker swaps in the others per tab.
  await cp(resolve(root, "src", "icons"), resolve(dir, "icons"), {
    recursive: true,
  });

  await writeManifest(target, dir);
}

function watchUrlcanon() {
  let timer;
  const rebuild = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      try {
        buildUrlcanon();
        console.log("rebuilt ui/src/lib/urlcanon.wasm");
      } catch (error) {
        console.error(
          `could not rebuild urlcanon.wasm: ${error instanceof Error ? error.message : error}`,
        );
      }
    }, 200);
  };

  watch(urlcanonDir, { recursive: true }, rebuild);
  for (const manifest of urlcanonManifests) watch(manifest, rebuild);
  console.log(`watching ${urlcanonDir} for wasm rebuilds`);
}

await copyStatic(targets[0], buildDir);

if (!watching && targets.length > 1) {
  // Both targets: the bundles were built once into the Chromium dir, so the
  // Firefox package is a copy with its manifest swapped. (A Chromium-only
  // buildDir is targets[0] by construction above.)
  await rm(firefoxDist, { recursive: true, force: true });
  await cp(dist, firefoxDist, { recursive: true });
  await writeManifest("firefox", firefoxDist);
}

if (!watching) {
  for (const target of targets) {
    console.log(`built ${outDirFor(target)}`);
  }
} else {
  // Vite watches the TypeScript and Svelte entries. HTML, CSS, icons and the
  // manifest are copied rather than bundled, so watch src/ for those too and
  // refresh the copies when they change.
  const src = resolve(root, "src");
  let timer;
  let queue = Promise.resolve();
  const refresh = () => {
    clearTimeout(timer);
    timer = setTimeout(() => {
      queue = queue
        .then(() => copyStatic(targets[0], buildDir))
        .catch((error) => {
          console.error(`could not refresh static files: ${error}`);
        });
    }, 100);
  };

  watch(src, { recursive: true }, (_event, file) => {
    if (file && /\.(ts|svelte)$/.test(file)) return;
    refresh();
  });
  watch(resolve(repo, "ui/src/lib/tokens.css"), refresh);
  watch(resolve(root, "package.json"), refresh);
  watchUrlcanon();

  console.log(`watching ${src}`);
  console.log("see extension/README.md for what to reload after a change");
}
