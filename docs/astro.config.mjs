// @ts-check
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

// GitHub Pages serves a project site under `/<repo>/`, so the deploy workflow
// fills these from `actions/configure-pages`. Local builds leave them unset and
// serve from the root. A custom domain only needs the same two variables.
export default defineConfig({
  site: process.env.DOCS_SITE || undefined,
  base: process.env.DOCS_BASE || undefined,
  integrations: [
    starlight({
      title: "mem2",
      description: "A private, searchable second memory for what you read.",
      sidebar: [
        {
          label: "Overview",
          items: [{ label: "Introduction", slug: "index" }],
        },
        {
          label: "Guides",
          items: [
            { label: "Configuration", slug: "configuration" },
            { label: "Deployment", slug: "deployment" },
            { label: "Releases", slug: "releases" },
            { label: "Development", slug: "development" },
          ],
        },
        {
          label: "Reference",
          items: [
            { label: "Architecture", slug: "architecture" },
            { label: "API", slug: "api" },
            { label: "Benchmark", slug: "benchmark" },
          ],
        },
      ],
    }),
  ],
});
