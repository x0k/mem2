<script lang="ts">
  import type { Snippet } from "svelte";
  import type { ClassValue } from "svelte/elements";

  // Labelled form-field wrapper unifying the extension's `label.field`
  // patterns and the web's `.field` inputs. The control is caller-rendered
  // (snippet), so it is styled via Tailwind arbitrary variants on the label
  // (`[&>input]:...` etc.) rather than a :global style block. Colours are
  // theme tokens from --mem2-* (theme.css).
  interface Props {
    label?: string;
    hint?: string;
    error?: string;
    forId?: string;
    class?: ClassValue;
    children: Snippet;
  }

  let { label, hint, error, forId, class: extra = "", children }: Props = $props();

  const controlClasses = [
    "[&>input]:w-full [&>input]:m-0 [&>input]:rounded-[7px] [&>input]:border [&>input]:border-line [&>input]:bg-canvas [&>input]:px-3 [&>input]:py-2 [&>input]:text-sm [&>input]:text-ink",
    "[&>textarea]:w-full [&>textarea]:m-0 [&>textarea]:rounded-[7px] [&>textarea]:border [&>textarea]:border-line [&>textarea]:bg-canvas [&>textarea]:px-3 [&>textarea]:py-2 [&>textarea]:text-sm [&>textarea]:text-ink",
    "[&>select]:w-full [&>select]:m-0 [&>select]:rounded-[7px] [&>select]:border [&>select]:border-line [&>select]:bg-canvas [&>select]:px-3 [&>select]:py-2 [&>select]:text-sm [&>select]:text-ink",
    // Checkboxes/radios keep their native auto width and accent colour; the
    // attribute selector outranks the plain `[&>input]:w-full` above.
    "[&>input[type='checkbox']]:w-auto [&>input[type='checkbox']]:p-0 [&>input[type='checkbox']]:accent-accent [&>input[type='radio']]:w-auto [&>input[type='radio']]:p-0 [&>input[type='radio']]:accent-accent",
  ];
</script>

<label class={["flex flex-col gap-1.5 text-muted", controlClasses, extra]} for={forId}>
  {#if label}<span class="text-[13px] text-muted">{label}</span>{/if}
  {@render children()}
  {#if error}
    <span class="text-xs leading-5 text-err">{error}</span>
  {:else if hint}
    <span class="text-xs leading-5 text-muted">{hint}</span>
  {/if}
</label>
