<script lang="ts">
  import { Button, PanelHead, Spinner, Switch } from "mem2-ui";

  import { icons } from "../icons";
  import { m } from "../paraglide/messages.js";

  let {
    onexport,
    onimport,
    onsyncpush,
    onsyncpull,
    onautosync,
    autoSync = false,
    syncing = false,
  }: {
    onexport: () => void;
    onimport: (file: File) => void;
    onsyncpush: () => void;
    onsyncpull: () => void;
    onautosync: (value: boolean) => void;
    autoSync?: boolean;
    syncing?: boolean;
  } = $props();

  const BackupIcon = icons.backup;
  const ExportIcon = icons.download;
  const ImportIcon = icons.upload;

  let importFileInput = $state<HTMLInputElement>();

  function pickFile(): void {
    importFileInput?.click();
  }

  function onImportFile(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files && input.files[0];
    input.value = "";
    if (file) onimport(file);
  }
</script>

<PanelHead icon={BackupIcon} title={m.backup_title()} headingLevel={1}>
  {m.backup_description()}
</PanelHead>

<div class="panel-body">
  <section class="group">
    <h2>{m.backup_server_heading()}</h2>

    <Switch
      checked={autoSync}
      onchange={(v) => onautosync(v)}
      title={m.backup_auto_sync_title()}
      description={m.backup_auto_sync_description()}
    />

    <div class="action-card">
      <div class="action-copy">
        <strong>{m.backup_to_server_title()}</strong>
        <span class="meta">
          {m.backup_to_server_before()}<code>mem2-extension/settings</code
          >{m.backup_to_server_after()}
        </span>
      </div>
      <Button variant="secondary" size="lg" disabled={syncing} onclick={onsyncpush}>
        {#if syncing}
          <Spinner /> {m.backup_working()}
        {:else}
          <ImportIcon class="icon-sm" aria-hidden="true" /> {m.backup_back_up_button()}
        {/if}
      </Button>
    </div>

    <div class="action-card">
      <div class="action-copy">
        <strong>{m.backup_restore_title()}</strong>
        <span class="meta">
          {m.backup_restore_description()}
        </span>
      </div>
      <Button variant="secondary" size="lg" disabled={syncing} onclick={onsyncpull}>
        {#if syncing}
          <Spinner /> {m.backup_working()}
        {:else}
          <ExportIcon class="icon-sm" aria-hidden="true" /> {m.backup_restore_button()}
        {/if}
      </Button>
    </div>
  </section>

  <section class="group">
    <h2>{m.backup_local_file_heading()}</h2>

    <div class="action-card">
      <div class="action-copy">
        <strong>{m.backup_export_title()}</strong>
        <span class="meta">
          {m.backup_export_description()}
        </span>
      </div>
      <Button variant="secondary" size="lg" onclick={onexport}>
        <ExportIcon class="icon-sm" aria-hidden="true" />
        {m.backup_export_button()}
      </Button>
    </div>

    <div class="action-card">
      <div class="action-copy">
        <strong>{m.backup_import_title()}</strong>
        <span class="meta">
          {m.backup_import_description()}
        </span>
      </div>
      <Button variant="secondary" size="lg" onclick={pickFile}>
        <ImportIcon class="icon-sm" aria-hidden="true" />
        {m.backup_import_button()}
      </Button>
      <input
        type="file"
        accept="application/json,.json"
        hidden
        bind:this={importFileInput}
        onchange={onImportFile}
      />
    </div>
  </section>
</div>

<style>
  .panel-body {
    display: flex;
    flex-direction: column;
    gap: 26px;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .group h2 {
    margin: 0;
    font-size: 18px;
    line-height: 1.25;
  }

  .action-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 15px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
  }

  .action-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .action-copy strong {
    color: var(--fg);
  }

  .action-copy .meta {
    max-width: 680px;
  }

  @media (max-width: 820px) {
    .action-card {
      align-items: flex-start;
      flex-direction: column;
    }
  }
</style>
