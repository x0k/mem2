# mem2 docs

The documentation site is an [Astro Starlight](https://starlight.astro.build/)
app. Content lives in `src/content/docs/`.

```sh
pnpm --filter mem2-docs run dev      # local preview
pnpm --filter mem2-docs run verify   # type-check and production build
```

The production output is in `dist/`.

## Deployment

`.github/workflows/docs.yml` builds the site on every push to `main` that
touches `docs/` and publishes it to GitHub Pages.

One-time setup: open the repository's **Settings → Pages** and set **Source** to
**GitHub Actions**. The site is served from `https://x0k.github.io/mem2/`; the
`/mem2` base is a constant in `astro.config.mjs`, the same in dev and production,
so a plain `pnpm --filter mem2-docs run build` reproduces the deployed output.
