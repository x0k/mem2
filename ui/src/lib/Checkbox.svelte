<script lang="ts">
  import type { ClassValue } from "svelte/elements";

  interface Props {
    /** Checked state. Bindable. */
    checked?: boolean;
    /** Mixed state (shown when neither all nor none): bound via the
     * native `indeterminate` DOM property, which has no HTML attribute. */
    indeterminate?: boolean;
    onchange?: (checked: boolean) => void;
    disabled?: boolean;
    ariaLabel?: string;
    title?: string;
    size?: "sm" | "md";
    class?: ClassValue;
  }

  let {
    checked = $bindable(false),
    indeterminate = $bindable(false),
    onchange,
    disabled = false,
    ariaLabel,
    title,
    size = "md",
    class: extra = "",
  }: Props = $props();
</script>

<input
  type="checkbox"
  bind:checked
  bind:indeterminate
  {disabled}
  aria-label={ariaLabel}
  {title}
  onchange={(event) => onchange?.(event.currentTarget.checked)}
  class={[
    "accent-accent focus-visible:outline-accent shrink-0 cursor-pointer focus-visible:outline-2 focus-visible:outline-offset-2 disabled:cursor-default disabled:opacity-45",
    size === "sm" ? "size-4" : "size-5",
    extra,
  ]}
/>
