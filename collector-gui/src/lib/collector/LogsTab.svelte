<script lang="ts">
  import { Button, Panel } from "mem2-ui";
  import { tick } from "svelte";

  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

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

  // Stick to the bottom only while the reader is near it; scrolling up
  // to read history must not be yanked back down by new lines.
  let stickToBottom = $state(true);

  function onLogsScroll(): void {
    const el = logsEl;
    if (!el) return;
    stickToBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
  }

  $effect(() => {
    const count = app.logLines.length;
    const el = logsEl;
    if (!el || count === 0 || !stickToBottom) return;
    void tick().then(() => {
      if (stickToBottom) el.scrollTop = el.scrollHeight;
    });
  });
</script>

<Panel title={m.logs_panel_title()} class="flex min-h-0 flex-1 flex-col">
  <p class="text-muted mb-2 text-sm">
    {m.logs_hint()}
  </p>
  <div class="mb-2 flex flex-wrap items-center gap-2">
    <input
      type="search"
      class="field w-full min-w-0 flex-1"
      placeholder={m.logs_search_placeholder()}
      aria-label={m.logs_search_aria_label()}
      disabled={app.logLines.length === 0}
      bind:value={filterText}
    />
    <Button
      variant="ghost"
      size="sm"
      class="shrink-0"
      disabled={app.logLines.length === 0}
      onclick={() => app.clearLogs()}>{m.logs_clear_button()}</Button
    >
    {#if filtering}
      <span class="text-muted text-xs"
        >{m.logs_filter_count({
          filtered: filteredLines.length,
          total: app.logLines.length,
        })}</span
      >
    {/if}
  </div>
  {#if app.logLines.length === 0}
    <div
      class="border-line bg-canvas flex min-h-0 flex-1 items-center justify-center rounded-md border p-3"
    >
      <p class="text-muted text-center text-sm">
        {m.logs_empty()}
      </p>
    </div>
  {:else if filtering && filteredLines.length === 0}
    <div
      class="border-line bg-canvas flex min-h-0 flex-1 items-center justify-center rounded-md border p-3"
    >
      <p class="text-muted text-center text-sm">{m.logs_no_matches()}</p>
    </div>
  {:else}
    <pre
      bind:this={logsEl}
      onscroll={onLogsScroll}
      class="border-line bg-canvas min-h-0 flex-1 overflow-y-auto rounded-md border p-3 font-mono text-xs leading-5 break-words whitespace-pre-wrap">{filteredLines.join(
        "\n",
      )}</pre>
  {/if}
</Panel>
