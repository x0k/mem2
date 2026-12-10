import type { Component } from "svelte";

/** Props accepted by the unplugin-icons Lucide components used in both apps. */
export type UiIcon = Component<{
  class?: string;
  "aria-hidden"?: boolean | "true" | "false";
}>;
