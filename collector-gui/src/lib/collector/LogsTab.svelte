<script lang="ts">
  import { Button, Panel } from "mem2-ui";
  import { tick } from "svelte";

  import { getApp } from "../store.svelte";

  const app = getApp();

  let logsEl = $state<HTMLPreElement | undefined>(undefined);
  let filterText = $state("");

  const filtering = $derived(filterText.trim() !== "");
  const filteredLines = $derived.by(() => {
    const needle = filterText.trim().toLowerCase();
    return needle
      ? app.logLines.filter((line) => line.toLowerCase().includes(needle))
      : app.logLines;
  });

  // Auto-scroll the log view whenever new lines arrive.
  $effect(() => {
    const count = app.logLines.length;
    const el = logsEl;
    if (!el || count === 0) return;
    void tick().then(() => {
      el.scrollTop = el.scrollHeight;
    });
  });
</script>

<Panel title="Logs" class="flex min-h-0 flex-1 flex-col">
  <p class="text-muted mb-2 text-sm">What the collector has been doing, newest at the bottom.</p>
  <div class="mb-2 flex flex-wrap items-center gap-2">
    <input
      type="search"
      class="field w-full min-w-0 flex-1"
      placeholder="Search log lines"
      aria-label="Search log lines"
      disabled={app.logLines.length === 0}
      bind:value={filterText}
    />
    <Button
      variant="ghost"
      size="sm"
      class="shrink-0"
      disabled={app.logLines.length === 0}
      title="Clears the lines shown here (not saved anywhere)"
      onclick={() => app.clearLogs()}>Clear</Button
    >
    {#if filtering}
      <span class="text-muted text-xs">{filteredLines.length} of {app.logLines.length} lines</span>
    {/if}
  </div>
  {#if app.logLines.length === 0}
    <div
      class="border-line bg-canvas flex min-h-0 flex-1 items-center justify-center rounded-md border p-3"
    >
      <p class="text-muted text-center text-sm">
        Nothing logged yet. Activity will appear here while collecting runs.
      </p>
    </div>
  {:else if filtering && filteredLines.length === 0}
    <div
      class="border-line bg-canvas flex min-h-0 flex-1 items-center justify-center rounded-md border p-3"
    >
      <p class="text-muted text-center text-sm">No log lines match your search.</p>
    </div>
  {:else}
    <pre
      bind:this={logsEl}
      class="border-line bg-canvas min-h-0 flex-1 overflow-y-auto rounded-md border p-3 font-mono text-xs leading-5 whitespace-pre-wrap">{filteredLines.join(
        "\n",
      )}</pre>
  {/if}
</Panel>
