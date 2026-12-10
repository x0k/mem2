<script lang="ts">
  import type { ClassValue } from "svelte/elements";
  import MonitorIcon from "~icons/lucide/monitor";
  import MoonIcon from "~icons/lucide/moon";
  import SunIcon from "~icons/lucide/sun";

  import type { ThemePreference } from "./theme.js";
  import { themeManager } from "./theme.svelte.js";
  import type { UiIcon } from "./types";

  // Segmented System / Light / Dark control, driven by the shared
  // themeManager: it reads the preference and resolved theme from the
  // manager, and choosing an option hands the new preference back to it.
  // Persisting the choice is the host app adapter's job (localStorage in
  // the web app, chrome.storage in the extension), not this control's.
  // The highlight follows the preference, not the resolved theme, so
  // "System" stays selected while the OS decides; its tooltip names the
  // resolved theme.
  interface Props {
    class?: ClassValue;
  }

  let { class: extra = "" }: Props = $props();

  const options: { value: ThemePreference; label: string; icon: UiIcon }[] = [
    { value: "system", label: "System", icon: MonitorIcon },
    { value: "light", label: "Light", icon: SunIcon },
    { value: "dark", label: "Dark", icon: MoonIcon },
  ];
</script>

<div
  class={["border-line bg-panel inline-flex items-center gap-0.5 rounded-md border p-0.5", extra]}
  role="radiogroup"
  aria-label="Theme"
>
  {#each options as option (option.value)}
    {@const Icon = option.icon}
    <button
      type="button"
      role="radio"
      aria-checked={themeManager.preference === option.value}
      aria-label={option.value === "system"
        ? `Theme: system (${themeManager.resolvedTheme} theme)`
        : `Theme: ${option.value}`}
      title={option.value === "system"
        ? `Theme: system (${themeManager.resolvedTheme} theme)`
        : `Theme: ${option.value}`}
      class={[
        "grid size-7 cursor-pointer place-items-center rounded-[5px] transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent",
        themeManager.preference === option.value
          ? "bg-accent-soft text-accent"
          : "text-muted hover:bg-panel-2 hover:text-ink",
      ]}
      onclick={() => themeManager.setPreference(option.value)}
    >
      <Icon class="size-4" aria-hidden="true" />
    </button>
  {/each}
</div>
