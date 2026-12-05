// TypeScript cannot resolve `.svelte` files on its own. svelte-check does the
// real component checking; this declaration is only so plain `tsc` can type the
// small mount entry points in popup.ts and options.ts.
declare module "*.svelte" {
  import type { Component } from "svelte";

  const component: Component<Record<string, unknown>>;
  export default component;
}
