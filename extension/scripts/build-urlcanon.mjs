// Compiles the shared `urlcanon` crate to WebAssembly and copies the module into
// `extension/src/`, where `urlcanon.ts` imports it with Vite's `?inline` query.
//
// Run this after changing `urlcanon/`:
//
//   pnpm --filter mem2-extension run urlcanon:build
//
// The service worker cannot use Vite's async WebAssembly imports (`?init` or a
// direct `.wasm` import): Chrome forbids top-level await in a service worker, and
// both forms make the module graph async. `?inline` instead gives us the bytes as
// a data URL, which we compile synchronously with `new WebAssembly.Module`.
//
// The result is committed so `verify` and the release build do not need a Rust
// toolchain (and the wasm32 target). `--check` fails when the committed copy is
// stale; it is only meaningful where `cargo` is available.

import { execFileSync } from "node:child_process";
import { copyFile, readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const extension = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(extension, "..");
const built = resolve(root, "target/wasm32-unknown-unknown/wasm/urlcanon.wasm");
const committed = resolve(extension, "src/urlcanon.wasm");
const check = process.argv.includes("--check");

// rustc names the wasm linker `lld` by default; every lld package also ships
// `wasm-ld`, so let cargo use whatever is on PATH.
execFileSync(
  "cargo",
  ["build", "--package", "urlcanon", "--target", "wasm32-unknown-unknown", "--profile", "wasm"],
  {
    cwd: root,
    stdio: "inherit",
    env: {
      ...process.env,
      CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER: "wasm-ld",
    },
  },
);

if (!check) {
  await copyFile(built, committed);
  console.log(`wrote ${committed}`);
} else {
  const [a, b] = await Promise.all([readFile(built), readFile(committed)]);
  if (!a.equals(b)) {
    console.error(
      "extension/src/urlcanon.wasm is stale; run `pnpm --filter mem2-extension run urlcanon:build`",
    );
    process.exit(1);
  }
  console.log("extension/src/urlcanon.wasm is up to date");
}
