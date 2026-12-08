<script lang="ts">
  import type { HTMLButtonAttributes } from "svelte/elements";

  import Button from "./Button.svelte";

  interface Props extends HTMLButtonAttributes {
    /** Visible text. The default reads "Remove". */
    label?: string;
    /**
     * `field` matches the height of a `.field` input, for buttons that sit in a
     * form row. `compact` suits tables and card headers.
     */
    align?: "field" | "compact";
  }

  let { label = "Remove", align = "compact", class: extra = "", ...rest }: Props = $props();
</script>

<Button
  size="sm"
  variant="danger-ghost"
  class={["shrink-0 whitespace-nowrap", align === "field" && "h-[2.375rem] px-2", extra]
    .filter(Boolean)
    .join(" ")}
  {...rest}
>
  {label}
</Button>
