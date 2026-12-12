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

  const TAB_OPTIONS: { value: CollectorTab; label: string; icon: UiIcon }[] = [
    { value: "sources", label: "Sources", icon: FolderOpen },
    { value: "logs", label: "Logs", icon: ScrollText },
    { value: "yaml", label: "Raw config", icon: FileCode },
  ];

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
    ariaLabel="Collector sections"
    bind:value={() => currentTab, (tab) => gotoCollectorTab(tab)}
    options={TAB_OPTIONS}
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
