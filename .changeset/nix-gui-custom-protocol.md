---
default: patch
---

# Nix GUI build now loads the embedded frontend

The Nix `mem2-collect-gui` package now enables Tauri's `custom-protocol` feature (forwarded by a new crate feature in `collector-gui/src-tauri/Cargo.toml` and turned on with `buildFeatures` in the flake). Plain cargo builds previously compiled the app in dev mode, so the webview pointed at the Vite dev server on `http://localhost:1420` and showed a white "Could not connect to localhost: Connection refused" screen outside `tauri dev`. Release bundles produced by `tauri build` are unaffected.
