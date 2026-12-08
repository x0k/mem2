<script lang="ts">
  import { icons } from "../icons";
  import PanelHead from "./PanelHead.svelte";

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
  const SyncIcon = icons.loading;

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

<PanelHead icon={BackupIcon} title="Backup">
  Move your pipeline, connection settings and uploaded site lists to another browser profile. The
  API key is never included in an export or a server backup.
</PanelHead>

<div class="panel-body">
  <section class="group">
    <h2>Server</h2>

    <label class="check switch-row">
      <input
        type="checkbox"
        checked={autoSync}
        onchange={(event) => onautosync(event.currentTarget.checked)}
      />
      <span>
        <strong>Sync automatically</strong>
        <span class="meta">
          Upload after saving; adopt the server copy when Settings opens if it is newer. Off by
          default; needs an API key.
        </span>
      </span>
    </label>

    <div class="action-card">
      <div class="action-copy">
        <strong>Back up to the server</strong>
        <span class="meta">
          Stores one verbatim settings document on the mem2 server, keyed by <code
            >mem2-extension/settings</code
          >. Backing up again replaces it in place. The API key is excluded.
        </span>
      </div>
      <button class="secondary with-icon" type="button" disabled={syncing} onclick={onsyncpush}>
        {#if syncing}
          <SyncIcon class="icon-sm spin" aria-hidden="true" /> Working…
        {:else}
          <ImportIcon class="icon-sm" aria-hidden="true" /> Back up
        {/if}
      </button>
    </div>

    <div class="action-card">
      <div class="action-copy">
        <strong>Restore from the server</strong>
        <span class="meta">
          Reads the settings document back and applies it here. The API key already configured in
          this profile is kept.
        </span>
      </div>
      <button class="secondary with-icon" type="button" disabled={syncing} onclick={onsyncpull}>
        {#if syncing}
          <SyncIcon class="icon-sm spin" aria-hidden="true" /> Working…
        {:else}
          <ExportIcon class="icon-sm" aria-hidden="true" /> Restore
        {/if}
      </button>
    </div>
  </section>

  <section class="group">
    <h2>Local file</h2>

    <div class="action-card">
      <div class="action-copy">
        <strong>Export settings</strong>
        <span class="meta">
          Downloads a JSON file with the pipeline, site lists and connection settings — without the
          API key.
        </span>
      </div>
      <button class="secondary with-icon" type="button" onclick={onexport}>
        <ExportIcon class="icon-sm" aria-hidden="true" /> Export
      </button>
    </div>

    <div class="action-card">
      <div class="action-copy">
        <strong>Import settings</strong>
        <span class="meta">
          Replaces the pipeline and, when present, the site lists. The API key already configured in
          this profile is kept.
        </span>
      </div>
      <button class="secondary with-icon" type="button" onclick={pickFile}>
        <ImportIcon class="icon-sm" aria-hidden="true" /> Import
      </button>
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

  .check.switch-row {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    margin: 0;
    padding: 14px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
    color: var(--fg);
  }

  .check.switch-row span {
    display: block;
  }

  .check.switch-row strong {
    font-weight: 600;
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
