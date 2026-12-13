import type { Component } from "svelte";

/** The closed set of assigned-category kinds (server categorization job). */
export type CategoryKind = "topic" | "durability" | "language";

/** Props accepted by the unplugin-icons Lucide components used in both apps. */
export type UiIcon = Component<{
  class?: string;
  "aria-hidden"?: boolean | "true" | "false";
}>;
