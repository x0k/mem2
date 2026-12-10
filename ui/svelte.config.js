import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

// Shared components are compiled by each consumer's Svelte plugin (web via
// SvelteKit, extension via its per-entry Vite builds), so this config only
// serves the package's own `svelte-check`.
export default {
  preprocess: vitePreprocess(),
};
