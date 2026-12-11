---
title: Development
description: "Build, test, benchmark and work on mem2."
---

```sh
nix develop path:.

mk d        # backend on 127.0.0.1:8799 + SvelteKit dev server on :5173
mk t        # unit tests, no network
mk c        # fmt + clippy + tests
mk w        # format check, type check, lint and build for the SPA
mk wd       # SvelteKit dev server alone, proxying the API to 127.0.0.1:8799
mk ext      # format check, type-check, lint, build and test the extension
mk extd     # watch build for the browser extension
mk docs     # type-check and build the documentation site
mk docsd    # Starlight dev server on 127.0.0.1:4321
mk e        # release binary + HTTP e2e test (set MEM2_E2E_EMBEDDINGS=1 for real endpoints)
mk ben      # offline 20 000-document benchmark
```

The `mkfile` is just a list of those cargo and pnpm commands.

The frontend is a SvelteKit (static adapter) + TypeScript workspace package in
`web/`, styled with Tailwind CSS. UI components shared with the extension live
in the `mem2-ui` workspace package in `ui/` (`src/lib`, packaged to `dist/` by
`@sveltejs/package`); both apps import from it and rebuild it before their own
builds, and its `tokens.css`/`theme.css` are the single source for the shared
palette. The Rust service is a crate in `server/`, and
the repository root is a Cargo workspace with `server` as its default member, so
`cargo run`, `cargo test` and `cargo clippy` still work from the root.
`pnpm --filter mem2-web run verify` runs the
formatter check, `svelte-check`, ESLint and the production build. The extension
uses the same formatter and ESLint setup, plus `tsc` and Vitest;
`pnpm --filter mem2-extension run verify` runs all of it. The extension build
also compiles `urlcanon` to WebAssembly, so it needs the Rust toolchain with the
`wasm32-unknown-unknown` target and `lld` (the Nix dev shell provides them).
`pnpm --filter mem2-web run build` writes `web/dist/`; `server/build.rs` embeds
that directory into the Rust binary.

Both UIs are localized en/ru with Paraglide JS v3: the web catalog is
`web/messages/{en,ru}.json` (ICU format, compiled to the git-ignored
`web/src/lib/paraglide/`), the extension's is `extension/messages/`
(compiled to `extension/src/paraglide/`). The web SPA uses a
stored-preference strategy (`localStorage` → `cookie` →
`preferredLanguage`), so switching reloads the same URL; the extension
persists the locale in `chrome.storage.local` and re-renders in place.
`compile:i18n` regenerates the output before typecheck/test (the Vite
plugins also compile on dev/build), and `check:i18n` (inlang check)
runs in both packages' `verify`. The shared `mem2-ui` package owns the
`localeManager`/`LanguageToggle` and the few strings its own components
render; extension worker-composed diagnostic strings and server API
messages stay English. A plain `cargo test` without Node still
compiles and serves a small placeholder page that names the missing build step,
so the Rust tests do not depend on Node. The runtime is Node 26 and the package
manager is pnpm 12 (the root `package.json` pins the exact pnpm version and
requires Node 26); run
`pnpm install` at the repository root after changing `pnpm-lock.yaml`.

`mk extd` watch-builds the extension into `extension/dist/` and recompiles
`urlcanon` when it changes. See
[`extension/README.md`](https://github.com/x0k/mem2/blob/main/extension/README.md)
for what to reload.

The SPA keeps the session in an `HttpOnly; Secure` cookie, so open the dev
server at `http://localhost:5173` (localhost is treated as a secure context).
A plain-HTTP LAN address will not store the cookie; use a TLS proxy there.

In static-token mode the dev server signs the browser in automatically: on a
page load it checks for a live session cookie, and exchanges `MEM2_TOKEN` from
`.env` for a fresh one when there is none or the old one has expired, so
`/account` starts authenticated. The token stays in the dev server. Signing out
affects the current page only; reloading signs in again.

The Postgres halves of the conformance and e2e tests skip unless a disposable
database is named. Use the `pgvector` image, because the tests need the
extension:

```sh
docker run -d --rm --name mem2-pg \
  -e POSTGRES_PASSWORD=mem2 -e POSTGRES_DB=mem2 \
  -p 55432:5432 pgvector/pgvector:pg16

docker exec mem2-pg createdb -U postgres mem2_e2e

MEM2_TEST_POSTGRES=postgres://postgres:mem2@127.0.0.1:55432/mem2 \
MEM2_E2E_DATABASE_URL=postgres://postgres:mem2@127.0.0.1:55432/mem2_e2e \
  cargo test --all-targets
```

Those URLs must name different databases: the conformance and e2e tests truncate
their tables, and Cargo runs test binaries in parallel.

If the checkout has no commit yet, pass `path:` to Nix (`nix develop path:.`);
once the files are tracked, plain `nix develop` works too.

The benchmark is offline and needs no API key. See
[benchmark](/benchmark/) for measured footprint and latency, and
[architecture](/architecture/) for the module map and request paths.
