// Prefixes root-absolute Markdown links with the site base.
//
// Astro does not rewrite `[Configuration](/configuration/)` when `base` is set,
// so on a project site (`/<repo>/`) every such link would point outside the
// site. The deploy workflow passes the base from `actions/configure-pages` in
// `DOCS_BASE`; local builds leave it empty and the links stay at the root.
//
// Starlight's `hero.actions` links are frontmatter, not Markdown, so they are
// written relative to the splash page instead.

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
