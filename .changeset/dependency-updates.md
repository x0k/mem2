---
default: patch
---

# Dependency updates and Nixpkgs 26.11 migration

All dependencies were updated to their latest releases. On the Rust side that includes sqlx 0.9, reqwest 0.13, jsonwebtoken 12, utoipa 6, tower-http 0.7, rusqlite 0.44 and base64 0.23 (the workspace MSRV rises from 1.85 to 1.94 to match, and about fifty nested conditionals collapsed into let-chains as clippy now suggests them). The JavaScript workspace moved to the latest Astro 7.5, Vite 8.4, SvelteKit 3.5.2 and Node 26 types; TypeScript stays on 6.0.3, the last release the lint and type-check tooling can load, since TypeScript 7 has no stable programmatic API for typescript-eslint, svelte-check or Astro's checker yet.

The Nix flake now tracks nixpkgs 26.11 (rustc 1.99.1) instead of 26.05, with the Docker and CI Rust pins raised to match. The OpenAPI document's `info.version` is now `OPENAPI_VERSION` in `server/src/lib.rs` ("1"), decoupled from the crate version so releases no longer rewrite the committed schema. Two latent Nix build issues surfaced and were fixed along the way: the web sandbox source now includes the Paraglide project and messages (its inlang plugins are vendored npm dependencies instead of CDN imports, so the build works offline), and the sandbox check phase gets a CA bundle for reqwest's platform verifier.
