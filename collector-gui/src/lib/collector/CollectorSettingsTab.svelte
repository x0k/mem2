<script lang="ts">
  import { page } from "$app/state";
  import { Button, SegmentedControl } from "mem2-ui";
  import Save from "~icons/lucide/save";

  import BusyLabel from "#lib/collector/BusyLabel.svelte";
  import CollectorSettingsForm from "#lib/collector/CollectorSettingsForm.svelte";
  import CollectorSettingsRaw from "#lib/collector/CollectorSettingsRaw.svelte";
  import { gotoCollectorSettings, type CollectorSettingsView } from "#lib/collector/tab";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  // Form/raw is URL state (`?view=`), so deep links and view switches
  // never desync from the page shell.
  const view = $derived<CollectorSettingsView>(
    page.url.searchParams.get("view") === "raw" ? "raw" : "form",
  );
  const viewOptions = $derived<{ value: CollectorSettingsView; label: string }[]>([
    { value: "form", label: m.collector_settings_view_form() },
    { value: "raw", label: m.collector_tab_raw_config() },
  ]);

  // Per-view body component and toolbar actions snippet.
  const views = {
    form: { content: CollectorSettingsForm, actions: formActions },
    raw: { content: CollectorSettingsRaw, actions: rawActions },
  } as const;
  const Content = $derived(views[view].content);
  const Actions = $derived(views[view].actions);

  let confirmDiscard = $state(false);

  // Raw view's reload confirmation (two-step, like Form's discard):
  // armed by the toolbar Reload button while the YAML is dirty.
  let confirmReload = $state(false);

  function confirmReloadDiscard(): void {
    confirmReload = false;
    app.doReload();
  }

  // A mounted reload confirmation is moot once a save clears the
  // dirty state via the store snapshot.
  $effect(() => {
    if (confirmReload && !app.yamlDirty) confirmReload = false;
  });

  function discardChangesClick(): void {
    if (!confirmDiscard) {
      confirmDiscard = true;
      return;
    }
    confirmDiscard = false;
    app.discardChanges();
  }
</script>

{#snippet formActions()}
  <span class="flex-1"></span>
  {#if app.dirty}
    <span class="text-warn text-sm font-medium">{m.sources_unsaved_changes()}</span>
    <Button variant="ghost" disabled={app.busy !== null} onclick={discardChangesClick}
      >{confirmDiscard ? m.sources_confirm_discard() : m.sources_discard_changes()}</Button
    >
  {/if}
  <BusyLabel />
  <Button
    variant="primary"
    disabled={!app.dirty || app.busy !== null || app.configReadOnly}
    onclick={() => {
      confirmDiscard = false;
      void app.doSaveSettings();
    }}><Save class="size-4 shrink-0" aria-hidden="true" />{m.sources_save_changes()}</Button
  >
{/snippet}

{#snippet rawActions()}
  <span class="flex-1"></span>
  {#if app.yamlDirty}
    <span class="text-warn text-sm font-medium">{m.yaml_unsaved_changes()}</span>
    {#if confirmReload}
      <Button variant="danger-ghost" disabled={app.busy !== null} onclick={confirmReloadDiscard}
        >{m.yaml_discard_unsaved_changes()}</Button
      >
      <Button variant="ghost" disabled={app.busy !== null} onclick={() => (confirmReload = false)}
        >{m.yaml_keep_editing()}</Button
      >
    {:else}
      <Button variant="ghost" disabled={app.busy !== null} onclick={() => (confirmReload = true)}
        >{m.yaml_reload_from_disk()}</Button
      >
    {/if}
  {/if}
  <BusyLabel />
  <Button
    variant="primary"
    disabled={app.busy !== null || !app.yamlDirty || app.configReadOnly}
    onclick={() => app.doSaveYaml()}
    ><Save class="size-4 shrink-0" aria-hidden="true" />{m.yaml_save_file()}</Button
  >
{/snippet}

<div class="flex min-h-0 flex-1 flex-col gap-4">
  <div class="flex flex-wrap items-center gap-3">
    <SegmentedControl
      variant="field"
      ariaLabel={m.collector_settings_view_aria_label()}
      bind:value={() => view, (v) => gotoCollectorSettings(v)}
      options={viewOptions}
    />
    {@render Actions()}
  </div>
  <fieldset
    disabled={app.configReadOnly}
    class="m-0 flex min-h-0 min-w-0 flex-1 flex-col border-0 p-0"
  >
    <Content />
  </fieldset>
</div>
