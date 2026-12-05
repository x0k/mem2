import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

// The popup and options pages are Svelte components with TypeScript. The
// service worker deliberately stays a plain TypeScript bundle: it must remain a
// single DOM-free file, and the Svelte runtime has no place in it.
export default {
  preprocess: vitePreprocess(),
};
