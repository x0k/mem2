// Prefixes root-absolute Markdown links with the site base.
//
// Astro does not rewrite `[Getting started](/getting-started/)` when `base` is
// set, so on the deployed site (`/mem2/`) every such link would point outside
// the site without this prefix. The base is the constant from `astro.config.mjs`,
// the same in dev and production.

/**
 * @param {string} base
 * @returns {false | { name: string, link: (node: any, ctx: any) => void }}
 */
export default function baseLinks(base) {
  const prefix = (base ?? "").replace(/\/+$/, "");
  if (!prefix) return false;
  return {
    name: "base-links",
    link(node, ctx) {
      if (node.url.startsWith("/") && !node.url.startsWith("//")) {
        ctx.setField(node, "url", `${prefix}${node.url}`);
      }
    },
  };
}
