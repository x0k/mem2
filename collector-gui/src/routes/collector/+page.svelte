<script lang="ts">
  import { page } from "$app/state";
  import { Tabs } from "mem2-ui";
  import { type UiIcon } from "mem2-ui/types.js";
  import FileCode from "~icons/lucide/file-code";
  import FolderOpen from "~icons/lucide/folder-open";
  import ScrollText from "~icons/lucide/scroll-text";

  import LogsTab from "#lib/collector/LogsTab.svelte";
  import SourcesTab from "#lib/collector/SourcesTab.svelte";
  import { gotoCollectorTab, isCollectorTab, type CollectorTab } from "#lib/collector/tab";
  import YamlTab from "#lib/collector/YamlTab.svelte";
  import { m } from "#lib/paraglide/messages.js";

  // Derived so tab labels re-render when the locale flips.
  const tabOptions = $derived.by<{ value: CollectorTab; label: string; icon: UiIcon }[]>(() => [
    { value: "sources", label: m.collector_tab_sources(), icon: FolderOpen },
    { value: "logs", label: m.collector_tab_logs(), icon: ScrollText },
    { value: "yaml", label: m.collector_tab_raw_config(), icon: FileCode },
  ]);

  // The tab is URL state: switching rewrites `?tab=` (replace), and
  // in-page gotos (settings → raw config) land on the same URL-driven
  // derived value, so the shell never desyncs. Anything else falls back
  // to Sources (SourcesTab still reads the legacy add-tab value itself).
  const currentTab = $derived.by<CollectorTab>(() => {
    const tab = page.url.searchParams.get("tab");
    if (isCollectorTab(tab)) return tab;
    return "sources";
  });
</script>

<div class="absolute inset-0 flex min-h-0 flex-col gap-4">
  <Tabs
    ariaLabel={m.collector_sections_aria_label()}
    bind:value={() => currentTab, (tab) => gotoCollectorTab(tab)}
    options={tabOptions}
  >
    {#snippet children(active)}
      {#if active === "sources"}
        <SourcesTab />
      {:else if active === "logs"}
        <LogsTab />
      {:else}
        <YamlTab />
      {/if}
    {/snippet}
  </Tabs>
</div>
