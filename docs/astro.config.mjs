// @ts-check
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

export default defineConfig({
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
