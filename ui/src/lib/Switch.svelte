<script lang="ts">
  import type { ClassValue } from "svelte/elements";
  // Replaces the duplicated `.check.switch-row` blocks in the extension's
  // CapturePanel/BackupPanel. Tailwind theme tokens from --mem2-* (theme.css).
  interface Props {
    checked?: boolean;
    title: string;
    description?: string;
    disabled?: boolean;
    onchange?: (checked: boolean) => void;
    class?: ClassValue;
  }

  let {
    checked = $bindable(false),
    title,
    description,
    disabled = false,
    onchange,
    class: extra = "",
  }: Props = $props();
</script>

<label
  class={[
    // Flex row centered as a whole: text on the left, a large checkbox pinned
    // to the right edge (like the buttons in the extension's action cards),
    // at the vertical center of the full box at any text height.
    "flex items-center gap-[9px] rounded-[10px] border border-line bg-panel p-[14px_16px] text-ink",
    disabled ? "cursor-default opacity-55" : "cursor-pointer",
    extra,
  ]}
>
  <span class="flex min-w-0 flex-1 flex-col">
    <strong class="font-semibold">{title}</strong>
    {#if description}<span class="text-xs leading-5 text-muted">{description}</span>{/if}
  </span>
  <input
    type="checkbox"
    class="size-5 shrink-0 cursor-pointer accent-accent disabled:cursor-default"
    bind:checked
    {disabled}
    onchange={(event) => onchange?.(event.currentTarget.checked)}
  />
</label>
