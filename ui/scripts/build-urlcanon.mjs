// Compiles the shared `urlcanon` crate to WebAssembly and copies the module
// into `ui/src/lib/`, where `urlcanon.ts` imports it with Vite's `?inline`
// query. The generated `.wasm` is committed there (regenerate it after crate
// changes and commit the result; the extension build also regenerates it in
// place) so web builds need no Rust toolchain.
//
//   pnpm --filter mem2-ui run urlcanon:build
//
// This needs `cargo`, the `wasm32-unknown-unknown` target and `lld` (the Nix
// dev shell provides all three).

import { execFileSync } from "node:child_process";
import { copyFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ui = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const root = resolve(ui, "..");
const built = resolve(root, "target/wasm32-unknown-unknown/wasm/urlcanon.wasm");
const generated = resolve(ui, "src/lib/urlcanon.wasm");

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
        "cargo not found; building `urlcanon.wasm` from the crate needs " +
          "Rust, the wasm32-unknown-unknown target and lld (the Nix dev shell provides them)",
        { cause: error },
      );
    }
    throw error;
  }

  copyFileSync(built, generated);
  process.stdout.write(`wrote ${generated}\n`);
}

if (import.meta.main) buildUrlcanon();
