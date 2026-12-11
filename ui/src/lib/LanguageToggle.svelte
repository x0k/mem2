<script lang="ts">
  import type { ClassValue } from "svelte/elements";

  import { APP_LOCALES, isAppLocale, uiString, type AppLocale } from "./locale.js";
  import { localeManager } from "./locale.svelte.js";
  import SegmentedControl from "./SegmentedControl.svelte";

  // Segmented EN/RU control, built on the shared SegmentedControl and
  // driven by the shared localeManager like ThemeToggle is driven by
  // themeManager: it reads the active locale and choosing an option hands
  // the new locale back to the manager. How the choice is persisted (and,
  // on the web, reloaded) is the host app adapter's job, not this control's.
  // The labels are the conventional language codes, identical in both
  // locales; the group label localizes.
  interface Props {
    class?: ClassValue;
  }

  let { class: extra = "" }: Props = $props();

  const codes: Record<AppLocale, string> = { en: "EN", ru: "RU" };
  const names: Record<AppLocale, string> = { en: "English", ru: "Русский" };

  // Derived so the group and option names re-localize with the locale.
  const options = $derived(
    APP_LOCALES.map((locale) => {
      const name = `${uiString(localeManager.locale, "languageLabel")}: ${names[locale]}`;
      return { value: locale, label: codes[locale], ariaLabel: name, title: name };
    }),
  );

  function choose(locale: AppLocale): void {
    if (!isAppLocale(locale) || locale === localeManager.locale) return;
    void localeManager.setLocale(locale);
  }
</script>

<SegmentedControl
  {options}
  bind:value={() => localeManager.locale, (v) => choose(v)}
  ariaLabel={uiString(localeManager.locale, "languageLabel")}
  class={extra}
/>
