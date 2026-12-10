//! Embeds the built SvelteKit SPA (`web/dist`) into the Rust binary.
//!
//! The frontend is a pnpm workspace package. `pnpm --filter mem2-web run build`
//! (or the Docker/CI stage) writes the SPA shell and hashed files under
//! `web/dist/` at the repository root; this script turns that directory into
//! `include_bytes!` constants
//! so the server keeps shipping as one executable. When the directory is absent
//! — a fresh checkout or a plain `cargo test` without Node — it writes a small
//! placeholder page instead, so the crate still compiles and the missing step is
//! visible at `/`.

use std::path::{Path, PathBuf};

fn main() {
    // The crate lives in `server/`; the SPA is a sibling package at the
    // repository root. Build-script paths are relative to the crate root.
    for path in [
        "../package.json",
        "../pnpm-lock.yaml",
        "../pnpm-workspace.yaml",
        "../web/dist",
        "../web/src",
        "../web/package.json",
        "../web/tsconfig.json",
        "../web/vite.config.ts",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.parent().expect("the crate lives in a workspace");
    let dist = root.join("web/dist");
    let index = dist.join("index.html");

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("spa.rs");
    let mut generated = String::new();

    if index.is_file() {
        generated.push_str("pub const BUILT: bool = true;\n");
        generated.push_str(&format!(
            "pub const INDEX_HTML: &str = include_str!(r#\"{}\"#);\n",
            index.display()
        ));

        let mut files = Vec::new();
        walk(&dist, &dist, &mut files);
        files.sort();

        generated.push_str("pub const ASSETS: &[Asset] = &[\n");
        for (relative, path) in files {
            if relative == "index.html" {
                continue;
            }
            generated.push_str(&format!(
                "    Asset {{ path: {:?}, bytes: include_bytes!(r#\"{}\"#), content_type: {:?} }},\n",
                relative,
                path.display(),
                content_type(&relative),
            ));
        }
        generated.push_str("];\n");
    } else {
        generated.push_str("pub const BUILT: bool = false;\n");
        generated.push_str(&format!(
            "pub const INDEX_HTML: &str = {:?};\n",
            placeholder()
        ));
        generated.push_str("pub const ASSETS: &[Asset] = &[];\n");
    }

    std::fs::write(out, generated).expect("write embedded SPA");
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, out);
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        out.push((relative, path));
    }
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn placeholder() -> &'static str {
    r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <meta name="color-scheme" content="light dark" />
    <meta name="mem2-token-required" content="__TOKEN_REQUIRED__" />
    <title>mem2 — SPA not built</title>
    <script>
      window.MEM2_TOKEN_REQUIRED = "__TOKEN_REQUIRED__" === "true";
    </script>
    <style>
      :root { color-scheme: light dark;
              --bg: #101014; --fg: #e6e6ec; --panel: #17171d;
              --line: #26262f; --accent: #7fb4ff; }
      @media (prefers-color-scheme: light) {
        :root { --bg: #f4f4f6; --fg: #17171d; --panel: #ffffff;
                --line: #d6d6df; --accent: #1c63d8; }
      }
      body { margin: 0; background: var(--bg); color: var(--fg);
             font: 15px/1.55 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif; }
      main { max-width: 640px; margin: 10vh auto; padding: 24px; }
      code { font-family: ui-monospace, "SF Mono", Menlo, monospace; font-size: 13px; }
      pre { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 12px; }
      a { color: var(--accent); }
    </style>
  </head>
  <body>
    <main>
      <h1>mem2</h1>
      <p>The API is running, but this binary was built without the Svelte app.</p>
      <p>Build it once and rebuild the server:</p>
      <pre><code>pnpm install
pnpm --filter mem2-web run build
cargo build --release</code></pre>
      <p>The Docker image and the Nix package do this automatically.</p>
      <p><a href="/health">/health</a> shows the active backend and auth mode.</p>
    </main>
  </body>
</html>
"#
}
