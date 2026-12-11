<script lang="ts">
  import { Button } from "mem2-ui";
  import type { HTMLButtonAttributes } from "svelte/elements";

  import { m } from "#lib/paraglide/messages.js";
  interface Props extends HTMLButtonAttributes {
    /** Visible text. Defaults to the localized remove label. */
    label?: string;
    /**
     * `field` matches the height of a `.field` input, for buttons that sit in a
     * form row. `compact` suits tables and card headers.
     */
    align?: "field" | "compact";
  }
  let {
    label = m.document_remove(),
    align = "compact",
    class: extra = "",
    ...rest
  }: Props = $props();
</script>

<Button
  size="sm"
  variant="danger-ghost"
  class={["shrink-0 whitespace-nowrap", align === "field" && "h-[2.375rem] px-2", extra]}
  {...rest}
>
  {label}
</Button>
