# mem2 docs

The documentation site is an [Astro Starlight](https://starlight.astro.build/)
app. Content lives in `src/content/docs/`.

```sh
pnpm --filter mem2-docs run dev      # local preview
pnpm --filter mem2-docs run verify   # type-check and production build
```

The production output is in `dist/`.
