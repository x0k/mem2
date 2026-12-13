// @ts-check
import { satteri } from "@astrojs/markdown-satteri";
import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";
import starlightLinksValidator from "starlight-links-validator";
import starlightLlmsTxt from "starlight-llms-txt";

import baseLinks from "./base-links.mjs";

// The site is deployed to GitHub Pages at `/mem2` — the same base in dev and
// in production, no configuration.
const docsBase = "/mem2";
export default defineConfig({
  site: "https://x0k.github.io",
  base: docsBase,
  markdown: {
    // Root-absolute links in the content, e.g. `[API](/api/)`. Starlight adds
    // its own mdast and hast plugins to this processor.
    processor: satteri({
      mdastPlugins: [baseLinks(docsBase)],
    }),
  },
  integrations: [
    starlight({
      title: "mem2",
      logo: { src: "./src/assets/logo.svg", alt: "mem2" },
      description: "A private, searchable second memory for what you read.",
      plugins: [starlightLinksValidator(), starlightLlmsTxt()],
      head: [
        {
          tag: "script",
          attrs: {
            "data-goatcounter": "https://mem2.counter.x0k.dev/count",
            async: true,
            src: "https://mem2.counter.x0k.dev/count.js",
          },
        },
      ],
      sidebar: [
        {
          label: "Start here",
          items: [
            { label: "Introduction", slug: "index" },
            { label: "Getting started", slug: "getting-started" },
          ],
        },
        {
          label: "Using mem2",
          items: [
            { label: "Capturing pages", slug: "capturing" },
            { label: "Android app", slug: "android" },
            { label: "Desktop app", slug: "desktop" },
            { label: "Searching", slug: "searching" },
            { label: "Retention", slug: "retention" },
          ],
        },
        {
          label: "Running your own",
          items: [
            { label: "Settings & API keys", slug: "settings" },
            { label: "From scripts", slug: "scripts" },
            { label: "Files, mail & feeds", slug: "collector" },
            { label: "Backup & upgrades", slug: "backup" },
            { label: "Changelog", slug: "changelog" },
            { label: "Troubleshooting", slug: "troubleshooting" },
          ],
        },
      ],
    }),
  ],
});
