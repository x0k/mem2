<script lang="ts">
  import type { ClassValue } from "svelte/elements";
  import MonitorIcon from "~icons/lucide/monitor";
  import MoonIcon from "~icons/lucide/moon";
  import SunIcon from "~icons/lucide/sun";

  import { uiString, uiThemeName } from "./locale.js";
  import { localeManager } from "./locale.svelte.js";
  import SegmentedControl from "./SegmentedControl.svelte";
  import type { ThemePreference } from "./theme.js";
  import { themeManager } from "./theme.svelte.js";
  import type { UiIcon } from "./types";

  // Segmented System / Light / Dark control, built on the shared
  // SegmentedControl and driven by the shared themeManager: it reads the
  // preference and resolved theme from the manager, and choosing an option
  // hands the new preference back to it. Persisting the choice is the host
  // app adapter's job (localStorage in the web app, chrome.storage in the
  // extension), not this control's. The highlight follows the preference,
  // not the resolved theme, so "System" stays selected while the OS
  // decides; its tooltip names the resolved theme.
  interface Props {
    class?: ClassValue;
  }

  let { class: extra = "" }: Props = $props();

  // Labels come from the shared locale dictionary (locale.ts): this
  // package has no Paraglide catalog of its own, and the host apps drive
  // the active locale through localeManager.
  const baseOptions: {
    value: ThemePreference;
    nameKey: "themeSystem" | "themeLight" | "themeDark";
    icon: UiIcon;
  }[] = [
    { value: "system", nameKey: "themeSystem", icon: MonitorIcon },
    { value: "light", nameKey: "themeLight", icon: SunIcon },
    { value: "dark", nameKey: "themeDark", icon: MoonIcon },
  ];

  function optionLabel(option: (typeof baseOptions)[number]): string {
    const name = uiString(localeManager.locale, option.nameKey);
    if (option.value !== "system") return name;
    const resolved = uiThemeName(localeManager.locale, themeManager.resolvedTheme);
    return `${name} (${resolved})`;
  }

  // Derived so the labels re-localize (and the "System" tooltip re-resolves)
  // when the locale or the OS theme changes. No visible text label: the
  // localized name is carried as the aria-label and tooltip instead.
  const options = $derived(
    baseOptions.map((option) => {
      const name = `${uiString(localeManager.locale, "themeLabel")}: ${optionLabel(option)}`;
      return { value: option.value, icon: option.icon, ariaLabel: name, title: name };
    }),
  );
</script>

<SegmentedControl
  {options}
  bind:value={() => themeManager.preference, (v) => themeManager.setPreference(v)}
  ariaLabel={uiString(localeManager.locale, "themeLabel")}
  class={extra}
/>
