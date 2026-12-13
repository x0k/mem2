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
    /** Inline checkbox+label row without the card chrome (form rows). */
    compact?: boolean;
  }

  let {
    checked = $bindable(false),
    title,
    description,
    disabled = false,
    onchange,
    class: extra = "",
    compact = false,
  }: Props = $props();
</script>

{#if compact}
  <label
    class={[
      "text-ink flex items-center gap-2 text-sm",
      disabled ? "cursor-default opacity-55" : "cursor-pointer",
      extra,
    ]}
  >
    <input
      type="checkbox"
      class="accent-accent size-4 shrink-0 cursor-pointer disabled:cursor-default"
      bind:checked
      {disabled}
      onchange={(event) => onchange?.(event.currentTarget.checked)}
    />
    <span class="flex items-baseline gap-1.5">
      <span class="font-medium">{title}</span>
      {#if description}<span class="text-muted text-xs">{description}</span>{/if}
    </span>
  </label>
{:else}
  <label
    class={[
      // Flex row centered as a whole: text on the left, a large checkbox pinned
      // to the right edge (like the buttons in the extension's action cards),
      // at the vertical center of the full box at any text height.
      "border-line bg-panel text-ink flex items-center gap-[9px] rounded-[10px] border p-[14px_16px]",
      disabled ? "cursor-default opacity-55" : "cursor-pointer",
      extra,
    ]}
  >
    <span class="flex min-w-0 flex-1 flex-col">
      <strong class="font-semibold">{title}</strong>
      {#if description}<span class="text-muted text-xs leading-5">{description}</span>{/if}
    </span>
    <input
      type="checkbox"
      class="accent-accent size-5 shrink-0 cursor-pointer disabled:cursor-default"
      bind:checked
      {disabled}
      onchange={(event) => onchange?.(event.currentTarget.checked)}
    />
  </label>
{/if}
