// TypeScript cannot resolve `.svelte` files on its own. svelte-check does the
// real component checking; this declaration is only so plain `tsc` can type the
// small mount entry points in popup.ts and options.ts.
/// <reference types="unplugin-icons/types/svelte" />
// Replaced by the build with `true` in `--watch`/`--dev` builds and `false`
// otherwise; left undefined for tests.
declare const __MEM2_DEV__: boolean;

declare module "*.svelte" {
  import type { Component } from "svelte";

  const component: Component<Record<string, unknown>>;
  export default component;
}
