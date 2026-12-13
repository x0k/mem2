<script lang="ts">
  import { INTERVAL_PRESETS, isPresetInterval } from "#lib/collector/interval";
  import { m } from "#lib/paraglide/messages.js";

  // Preset-or-custom interval editor shared by Settings (default
  // interval) and the per-source selects. Explicit custom-mode state:
  // deriving "custom" from the value alone strands the select on
  // "Custom…" with no input when the current value is a preset.
  let {
    value = $bindable(),
    label,
  }: {
    value: number | null | undefined;
    label: string;
  } = $props();

  let custom = $state(false);
  const showCustom = $derived(custom || !isPresetInterval(value));

  function choose(raw: string): void {
    if (raw === "custom") {
      custom = true;
      return;
    }
    custom = false;
    const parsed = Number(raw);
    if (Number.isFinite(parsed)) value = parsed;
  }
</script>

<div class="flex items-center gap-2">
  <select
    class="field w-auto shrink-0"
    aria-label={label}
    value={showCustom ? "custom" : String(value)}
    onchange={(event) => choose(event.currentTarget.value)}
  >
    {#each INTERVAL_PRESETS as preset (preset.value)}
      <option value={String(preset.value)}>{preset.label}</option>
    {/each}
    <option value="custom">{m.interval_custom()}</option>
  </select>
  {#if showCustom}
    <input
      type="number"
      min="5"
      class="field w-24"
      aria-label={m.interval_custom_aria_label()}
      bind:value
    />
    <span class="text-muted text-sm">{m.interval_seconds({ count: value ?? 0 })}</span>
    {#if value != null && value < 5}
      <span class="text-err text-xs">{m.interval_minimum_seconds()}</span>
    {/if}
  {/if}
</div>
