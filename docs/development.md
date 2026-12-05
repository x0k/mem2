# Development

```sh
nix develop path:.

mk dev      # cargo run on 127.0.0.1:8799
mk test     # unit tests, no network
mk check    # fmt + clippy + tests
mk w        # format check, type check, lint and build for the SPA
mk wd       # SvelteKit dev server, proxying the API to 127.0.0.1:8799
mk e2e      # release binary + HTTP e2e test (set MEM2_E2E_EMBEDDINGS=1 for real endpoints)
mk bench    # offline 20 000-document benchmark
```

The `mkfile` is just a list of those cargo and pnpm commands.

The frontend is a SvelteKit (static adapter) + TypeScript workspace package in
`web/`, styled with Tailwind CSS. `oxfmt` formats it and ESLint checks it;
`pnpm --filter mem2-web run verify` runs the formatter check, `svelte-check`,
ESLint and the production build. `pnpm --filter mem2-web run build` writes
`web/dist/`; `build.rs` embeds that directory into the Rust binary. A plain
`cargo test` without Node still compiles and serves a small placeholder page
that names the missing build step, so the Rust tests do not depend on Node. The
package manager is pnpm 12 (the root `package.json` pins the exact version); run
`pnpm install` at the repository root after changing `pnpm-lock.yaml`.

The SPA keeps the session in an `HttpOnly; Secure` cookie, so open the dev
server at `http://localhost:5173` (localhost is treated as a secure context).
A plain-HTTP LAN address will not store the cookie; use a TLS proxy there.

The Postgres halves of the conformance and e2e tests skip unless a disposable
database is named. Use the `pgvector` image, because the tests need the
extension:

```sh
docker run -d --rm --name mem2-pg \
  -e POSTGRES_PASSWORD=mem2 -e POSTGRES_DB=mem2 \
  -p 55432:5432 pgvector/pgvector:pg16

docker exec mem2-pg createdb -U postgres mem2_migrate
docker exec mem2-pg createdb -U postgres mem2_e2e

MEM2_TEST_POSTGRES=postgres://postgres:mem2@127.0.0.1:55432/mem2 \
MEM2_TEST_POSTGRES_MIGRATE=postgres://postgres:mem2@127.0.0.1:55432/mem2_migrate \
MEM2_E2E_DATABASE_URL=postgres://postgres:mem2@127.0.0.1:55432/mem2_e2e \
  cargo test --all-targets
```

Those URLs must name different databases: the conformance and e2e tests truncate
their tables, and Cargo runs test binaries in parallel.

If the checkout has no commit yet, pass `path:` to Nix (`nix develop path:.`);
once the files are tracked, plain `nix develop` works too.

The benchmark is offline and needs no API key. See
[`benchmark.md`](benchmark.md) for measured footprint and latency, and
[`architecture.md`](architecture.md) for the module map and request paths.
