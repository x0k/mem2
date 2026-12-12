// Compiles the shared `urlcanon` crate to WebAssembly and copies the module
// into `ui/src/lib/`, where the shared `mem2-ui/urlcanon.js` loader imports
// it with Vite's `?inline` query.
//
// The generated module is committed there (the web app consumes it with no
// Rust toolchain), but this build still recompiles it in place before
// bundling, so the extension always ships the current crate — and a crate
// change shows up as a dirty `ui/src/lib/urlcanon.wasm` to commit. To rebuild
// it by itself:
//
//   pnpm --filter mem2-extension run urlcanon:build
//
// This needs `cargo`, the `wasm32-unknown-unknown` target and `lld` (the Nix dev
// shell provides all three).
//
// The service worker cannot use Vite's async WebAssembly imports (`?init` or a
// direct `.wasm` import): Chrome forbids top-level await in a service worker, and
// both forms make the module graph async. `?inline` instead gives us the bytes as
// a data URL, which we compile synchronously with `new WebAssembly.Module`.

import { execFileSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const extension = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(extension, "..");
const built = resolve(root, "target/wasm32-unknown-unknown/wasm/urlcanon.wasm");
const generated = resolve(root, "ui/src/lib/urlcanon.wasm");

export function buildUrlcanon() {
  // rustc names the wasm linker `lld` by default; every lld package also ships
  // `wasm-ld`, so let cargo use whatever is on PATH.
  try {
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
  } catch (error) {
    if (error && error.code === "ENOENT") {
      throw new Error(
        "cargo not found; the extension builds `urlcanon.wasm` from the crate, so it needs " +
          "Rust, the wasm32-unknown-unknown target and lld (the Nix dev shell provides them)",
        { cause: error },
      );
    }
    throw error;
  }

  copyFileSync(built, generated);
  console.log(`wrote ${generated}`);
}

if (import.meta.main) buildUrlcanon();
