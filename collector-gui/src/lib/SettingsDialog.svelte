<script lang="ts">
  import { Alert, Button, Field, LanguageToggle, PanelHead, Spinner, ThemeToggle } from "mem2-ui";
  import PlugZap from "~icons/lucide/plug-zap";
  import Server from "~icons/lucide/server";
  import SlidersHorizontal from "~icons/lucide/sliders-horizontal";
  import X from "~icons/lucide/x";

  import CheckResultsList from "#lib/collector/CheckResultsList.svelte";
  import { modalDialog } from "#lib/modal";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  // Typed replacement API key for the OS keyring; blank keeps the current
  // key (keyring, literal, or env). Stored via the backend on Save and
  // cleared here, so it never sits in the form config (whose view is
  // redacted anyway).
  let apiKeyInput = $state("");

  const apiKeyHint = $derived.by(() => {
    const server = app.config?.server;
    if (server?.__keyringTokenSet) return m.settings_api_key_hint_keyring();
    if (server?.__tokenLiteralSet) return m.settings_api_key_hint_literal();
    return m.settings_api_key_hint_env();
  });

  // Two-step Discard: first click arms, second executes (restores the
  // load/save snapshot, dropping all unsaved form edits).
  let confirmDiscard = $state(false);

  function discardSettings(): void {
    if (!confirmDiscard) {
      confirmDiscard = true;
      return;
    }
    confirmDiscard = false;
    apiKeyInput = "";
    app.discardChanges();
  }

  function saveSettings(): void {
    const key = apiKeyInput.trim();
    // In read-only mode doSaveSettings is a no-op in the store (the
    // server URL lives in the config file and cannot change), but
    // the API key is keyring-only, so storing it still works.
    if (!key) {
      app.doSaveSettings();
      return;
    }
    app.setServerApiKeyValue(key, (stored) => {
      if (!stored) return;
      apiKeyInput = "";
      app.doSaveSettings();
    });
  }

  // Same keyring store first, so testing right after typing a new key
  // checks that key (the draft check itself does not save the config).
  function testConnection(): void {
    const key = apiKeyInput.trim();
    if (!key) {
      app.checkConnectionDraft();
      return;
    }
    app.setServerApiKeyValue(key, (stored) => {
      if (!stored) return;
      apiKeyInput = "";
      app.checkConnectionDraft();
    });
  }

  // On open: reset the armed Discard confirmation.
  $effect(() => {
    if (!app.settingsOpen) return;
    confirmDiscard = false;
  });
</script>

{#if app.settingsOpen}
  <dialog
    {@attach modalDialog("input")}
    aria-labelledby="settings-title"
    oncancel={(event) => {
      event.preventDefault();
      app.closeSettings();
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) app.closeSettings();
    }}
    class="border-line bg-panel text-ink m-auto flex max-h-[90vh] w-[min(94vw,58rem)] flex-col rounded-xl border p-0 shadow-2xl backdrop:bg-black/70"
  >
    <div class="flex items-center justify-between gap-3 px-8 pt-5 pb-3">
      <h2 id="settings-title" class="text-lg font-semibold">{m.settings_title()}</h2>
      <Button
        variant="ghost"
        size="sm"
        aria-label={m.settings_close_aria()}
        onclick={() => app.closeSettings()}
      >
        <X class="size-4 shrink-0" aria-hidden="true" />
      </Button>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto px-8 pb-4">
      {#if !app.config}
        {#if app.loadFailed}
          <p class="text-err text-sm">{m.settings_load_failed()}</p>
          <Button class="mt-2" onclick={() => app.retryLoad()}>{m.settings_retry()}</Button>
        {:else}
          <p class="text-muted flex items-center gap-2 text-sm">
            <Spinner />
            {m.settings_loading()}
          </p>
        {/if}
      {:else}
        {const cfg = $derived(app.config)}
        <div class="space-y-6">
          <section>
            <PanelHead
              title={m.settings_connection_title()}
              description={m.settings_connection_description()}
              icon={Server}
            />
            <div class="mt-4 space-y-4">
              {#if cfg.server.__tokenLiteralSet}
                <Alert variant="warning">
                  {m.settings_token_literal_alert()}
                </Alert>
              {/if}
              <div class="grid gap-4 sm:grid-cols-2">
                <Field label={m.settings_url_label()} hint={m.settings_url_hint()}>
                  <input
                    bind:value={cfg.server.url}
                    placeholder="http://127.0.0.1:8799"
                    disabled={app.configReadOnly}
                  />
                </Field>
                <Field label={m.settings_api_key_label()} hint={apiKeyHint}>
                  <input
                    type="password"
                    autocomplete="off"
                    bind:value={apiKeyInput}
                    placeholder={cfg.server.__keyringTokenSet
                      ? m.settings_api_key_placeholder_stored()
                      : m.settings_api_key_placeholder_paste()}
                  />
                </Field>
              </div>
              <div>
                <Button variant="secondary" disabled={app.busy !== null} onclick={testConnection}
                  ><PlugZap
                    class="size-4 shrink-0"
                    aria-hidden="true"
                  />{m.settings_test_connection()}</Button
                >
              </div>
              <CheckResultsList results={app.checkResults} />
            </div>
          </section>

          <section>
            <PanelHead title={m.settings_general_title()} icon={SlidersHorizontal} />
            <div class="mt-4">
              {#if app.availableUpdate}
                <Alert variant="info" class="mb-3">
                  <span class="flex flex-wrap items-center gap-2">
                    <span class="flex-1"
                      >{m.settings_update_available({ version: app.availableUpdate.version })}</span
                    >
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={app.busy !== null}
                      onclick={() => app.downloadAvailableUpdate()}
                      >{m.settings_update_download_restart()}</Button
                    >
                  </span>
                </Alert>
              {:else if app.automaticUpdatesDisabled}
                <div class="mb-3 flex flex-wrap items-center gap-2">
                  <p class="text-muted flex-1 text-sm">
                    {m.settings_automatic_automatic_updates_disabled()}
                  </p>
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={app.busy !== null}
                    onclick={() => app.checkForUpdateNow()}>{m.settings_check_for_updates()}</Button
                  >
                </div>
              {/if}
              <div class="grid gap-4 sm:grid-cols-2">
                <div>
                  <span class="text-muted block text-[13px]">{m.settings_theme_label()}</span>
                  <ThemeToggle class="mt-1.5 w-full [&>button]:flex-1" />
                  <p class="text-muted mt-1.5 text-xs leading-5">{m.settings_theme_hint()}</p>
                </div>
                <div>
                  <span class="text-muted block text-[13px]">{m.settings_language_label()}</span>
                  <LanguageToggle class="mt-1.5 w-full [&>button]:flex-1" />
                  <p class="text-muted mt-1.5 text-xs leading-5">{m.settings_language_hint()}</p>
                </div>
              </div>
            </div>
          </section>
        </div>
      {/if}
    </div>
    <div class="border-line flex flex-wrap items-center gap-2 border-t px-8 py-4">
      {#if app.dirty || apiKeyInput.trim()}
        <span class="text-warn text-sm font-medium">{m.settings_unsaved_changes()}</span>
        <Button variant="ghost" disabled={app.busy !== null} onclick={discardSettings}
          >{confirmDiscard ? m.settings_confirm_discard() : m.settings_discard_changes()}</Button
        >
      {/if}
      <span class="flex-1"></span>
      <Button variant="ghost" onclick={() => app.closeSettings()}>{m.settings_close()}</Button>
      <Button
        variant="primary"
        disabled={(!app.dirty && !apiKeyInput.trim()) ||
          app.busy !== null ||
          (app.configReadOnly && !apiKeyInput.trim())}
        onclick={saveSettings}>{m.settings_save_changes()}</Button
      >
    </div>
  </dialog>
{/if}
