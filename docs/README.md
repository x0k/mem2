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
**GitHub Actions**. A project site is served from
`https://<owner>.github.io/<repo>/`; the workflow reads the origin and base path
from `actions/configure-pages`, so neither is hard-coded. A custom domain works
without a workflow change: Pages reports the new origin and an empty base path.

To reproduce the Pages build locally:

```sh
DOCS_SITE=https://x0k.github.io DOCS_BASE=/mem2 pnpm --filter mem2-docs run build
```
