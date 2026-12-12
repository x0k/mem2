<script lang="ts">
  import { Alert, Badge, Button, Field, Panel, Spinner } from "mem2-ui";
  import { tick } from "svelte";
  import type { Attachment } from "svelte/attachments";
  import PlugZap from "~icons/lucide/plug-zap";
  import Server from "~icons/lucide/server";
  import SlidersHorizontal from "~icons/lucide/sliders-horizontal";
  import Wrench from "~icons/lucide/wrench";
  import X from "~icons/lucide/x";

  import { INTERVAL_PRESETS, isPresetInterval } from "./collector/interval";
  import { gotoCollectorTab } from "./collector/tab";
  import { getApp } from "./store.svelte";

  const app = getApp();

  const OCR_MODES = ["", "auto", "force", "skip"];

  // Explicit custom-mode state: deriving "custom" from the value alone
  // strands the select on "Custom…" with no input when the current value
  // happens to be a preset (choosing Custom… changes no value).
  let intervalCustom = $state(false);

  function setIntervalPreset(raw: string): void {
    if (!app.config) return;
    if (raw === "custom") {
      // Mode only: entering custom editing must not change the value
      // (interval_secs is canonicalized to a number at load).
      intervalCustom = true;
      return;
    }
    intervalCustom = false;
    const parsed = Number(raw);
    if (Number.isFinite(parsed)) app.config.interval_secs = parsed;
  }
  const COMMAND_CAPABILITIES = [
    "extract_pdf_text",
    "ocr_image",
    "ocr_pdf",
    "render_pdf_pages",
    "transcribe",
    "fetch_subtitles",
    "download_audio",
    "extract_audio",
    "extract_subtitles",
    "segment_audio",
    "prepare_pdf",
    "pre_extract",
    "post_capture",
  ];

  let toolsAdvanced = $state(false);

  // Typed replacement API key for the OS keyring; blank keeps the current
  // key (keyring, literal, or env). Stored via the backend on Save and
  // cleared here, so it never sits in the form config (whose view is
  // redacted anyway).
  let apiKeyInput = $state("");

  const apiKeyHint = $derived.by(() => {
    const server = app.config?.server;
    if (server?.__keyringTokenSet)
      return "A key is stored in your OS keyring. Type a new one to replace it — it takes effect on the next check or run, no restart needed. Leave blank to keep it.";
    if (server?.__tokenLiteralSet)
      return "A key is saved in the config file. Type a new one to move it into your OS keyring, or leave blank to keep it.";
    return "Type your server API key to store it in your OS keyring (this device only, never in the config file). Or leave blank to keep using the MEM2_API_KEY environment variable.";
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

  async function saveSettings(): Promise<void> {
    const key = apiKeyInput.trim();
    if (key) {
      if (!(await app.setServerApiKeyValue(key))) return;
      apiKeyInput = "";
    }
    app.doSaveSettings();
  }

  // Same keyring store first, so testing right after typing a new key
  // checks that key (the draft check itself does not save the config).
  async function testConnection(): Promise<void> {
    const key = apiKeyInput.trim();
    if (key) {
      if (!(await app.setServerApiKeyValue(key))) return;
      apiKeyInput = "";
    }
    app.checkConnectionDraft();
  }

  // Deep-link focus: when Settings is opened aimed at one program
  // command, expand the Program commands section and focus its input
  // once the DOM has updated. Clearing the pending focus makes this
  // effect re-run as a no-op, so it cannot loop.
  $effect(() => {
    if (app.settingsOpen) {
      intervalCustom = false;
      confirmDiscard = false;
    }
  });

  $effect(() => {
    if (!app.settingsOpen || !app.settingsFocusCommand) return;
    const name = app.settingsFocusCommand;
    toolsAdvanced = true;
    void tick().then(() => {
      document.getElementById(`tool-command-${name}`)?.focus();
      app.clearSettingsFocus();
    });
  });

  const configuredCommandCount = $derived.by(() => {
    const cfg = app.config;
    return cfg
      ? COMMAND_CAPABILITIES.filter((capability) =>
          typeof cfg.tools?.commands?.[capability] === "string"
            ? cfg.tools.commands[capability].trim().length > 0
            : false,
        ).length
      : 0;
  });

  // Same plain-language label mapping as the other check-result lists
  // (duplicated per existing pattern in this codebase).
  function plainCheckLabel(label: string): string {
    const lower = label.toLowerCase();
    if (lower.startsWith("mem2 server")) return "Your mem2 server";
    if (lower.includes("token env")) return "Sign-in key";
    if (lower.includes("stt api")) return "Speech-to-text service";
    if (lower.includes("config")) return "Settings file";
    if (lower.startsWith("feed ")) return `News feed ${label.slice(5)}`.trim();
    if (lower.startsWith("imap ")) return `Email inbox ${label.slice(5)}`.trim();
    if (lower.startsWith("youtube api ")) return `YouTube channel ${label.slice(12)}`.trim();
    return label;
  }

  function setCommand(name: string, value: string): void {
    if (!app.config) return;
    app.config.tools ??= { stt: {}, commands: {} };
    app.config.tools.commands ??= {};
    if (value) app.config.tools.commands[name] = value;
    else delete app.config.tools.commands[name];
  }

  function editRawYaml(): void {
    app.closeSettings();
    gotoCollectorTab("yaml");
  }

  // Same lifecycle as ConnectionSetupDialog: open as a native modal on
  // mount, close on teardown. Reads no reactive state, so it runs once.
  const modalDialog: Attachment<HTMLDialogElement> = (element) => {
    element.showModal();
    return () => {
      element.close();
    };
  };
</script>

{#if app.settingsOpen}
  <dialog
    {@attach modalDialog}
    aria-labelledby="settings-title"
    oncancel={(event) => {
      event.preventDefault();
      app.closeSettings();
    }}
    onclick={(event) => {
      if (event.target === event.currentTarget) app.closeSettings();
    }}
    class="border-line bg-panel text-ink m-auto flex max-h-[90vh] w-[min(94vw,44rem)] flex-col rounded-xl border p-0 shadow-2xl backdrop:bg-black/70"
  >
    <div class="flex items-center justify-between gap-3 px-6 pt-5 pb-3">
      <h2 id="settings-title" class="text-lg font-semibold">Settings</h2>
      <Button
        variant="ghost"
        size="sm"
        aria-label="Close settings"
        onclick={() => app.closeSettings()}
      >
        <X class="size-4 shrink-0" aria-hidden="true" />
      </Button>
    </div>
    <div class="min-h-0 flex-1 overflow-y-auto px-6 pb-4">
      {#if !app.config}
        {#if app.loadFailed}
          <p class="text-err text-sm">Couldn't load the configuration.</p>
          <Button class="mt-2" onclick={() => app.retryLoad()}>Retry</Button>
        {:else}
          <p class="text-muted flex items-center gap-2 text-sm">
            <Spinner /> Loading configuration…
          </p>
        {/if}
      {:else}
        {const cfg = $derived(app.config)}
        <div class="space-y-4">
          <Panel
            title="Connection"
            description="Used by both the client (search, capture) and the collector."
            icon={Server}
          >
            <div class="space-y-3">
              {#if cfg.server.__tokenLiteralSet}
                <Alert variant="warning">
                  A literal API token exists in the config file. Paste a key below to move it into
                  your OS keyring, then edit the raw YAML to remove the literal.
                </Alert>
              {/if}
              <div class="grid gap-3 sm:grid-cols-2">
                <Field label="URL" hint="Base URL of your mem2 server.">
                  <input bind:value={cfg.server.url} placeholder="http://127.0.0.1:8799" />
                </Field>
                <Field label="API key" hint={apiKeyHint}>
                  <input
                    type="password"
                    autocomplete="off"
                    bind:value={apiKeyInput}
                    placeholder={cfg.server.__keyringTokenSet
                      ? "Stored in keyring"
                      : "Paste API key"}
                  />
                </Field>
              </div>
              <div>
                <Button
                  variant="secondary"
                  disabled={app.busy !== null}
                  onclick={() => void testConnection()}
                  ><PlugZap class="size-4 shrink-0" aria-hidden="true" />Test connection</Button
                >
              </div>
              {#if app.checkResults.length > 0}
                <ul class="space-y-2">
                  {#each app.checkResults as result (result.label)}
                    <li class="flex flex-wrap items-center gap-2">
                      <span class="font-medium">{plainCheckLabel(result.label)}</span>
                      <Badge variant={result.ok ? "accent" : "error"}
                        >{result.ok ? "Works" : "Problem"}</Badge
                      >
                      <span class="text-muted text-sm break-all">{result.message}</span>
                    </li>
                  {/each}
                </ul>
              {/if}
            </div>
          </Panel>

          <Panel title="General" icon={SlidersHorizontal}>
            <div class="grid gap-3 sm:grid-cols-2">
              <Field
                label="Default check interval"
                hint="How often sources without their own interval are checked."
              >
                <div class="flex items-center gap-2">
                  <select
                    class="field w-auto shrink-0"
                    aria-label="Default check interval"
                    value={intervalCustom || !isPresetInterval(cfg.interval_secs)
                      ? "custom"
                      : String(cfg.interval_secs)}
                    onchange={(event) => setIntervalPreset(event.currentTarget.value)}
                  >
                    {#each INTERVAL_PRESETS as preset (preset.value)}
                      <option value={String(preset.value)}>{preset.label}</option>
                    {/each}
                    <option value="custom">Custom…</option>
                  </select>
                  {#if intervalCustom || !isPresetInterval(cfg.interval_secs)}
                    <input
                      type="number"
                      min="1"
                      class="field w-24"
                      aria-label="Custom interval in seconds"
                      bind:value={cfg.interval_secs}
                    />
                    <span class="text-muted text-sm">seconds</span>
                  {/if}
                </div>
              </Field>
            </div>
          </Panel>

          <Panel title="Tools" icon={Wrench}>
            <div class="space-y-4">
              <div class="grid gap-3 sm:grid-cols-2">
                <Field label="OCR mode" hint="How scanned PDFs are handled.">
                  <select
                    value={cfg.tools.ocr_mode ?? ""}
                    onchange={(event) => {
                      const value = event.currentTarget.value;
                      cfg.tools.ocr_mode = value === "" ? null : value;
                    }}
                  >
                    {#each OCR_MODES as mode (mode || "(default)")}
                      <option value={mode}>{mode || "(default — auto)"}</option>
                    {/each}
                  </select>
                </Field>
              </div>

              <div>
                <h3 class="text-sm font-semibold">Speech-to-text (STT)</h3>
                <div class="mt-2 grid gap-3 sm:grid-cols-2">
                  <Field label="URL">
                    <input
                      bind:value={cfg.tools.stt.url}
                      placeholder="https://api.openai.com/v1/audio/transcriptions"
                    />
                  </Field>
                  <Field label="Model">
                    <input bind:value={cfg.tools.stt.model} placeholder="whisper-1" />
                  </Field>
                  <Field label="API key env var">
                    <input bind:value={cfg.tools.stt.api_key_env} placeholder="OPENAI_API_KEY" />
                  </Field>
                  <Field label="Language">
                    <input bind:value={cfg.tools.stt.language} placeholder="en" />
                  </Field>
                  <Field label="Chunk size (MiB)">
                    <input type="number" min="1" max="25" bind:value={cfg.tools.stt.chunk_mb} />
                  </Field>
                  <Field label="Chunk duration (seconds)">
                    <input type="number" min="1" bind:value={cfg.tools.stt.chunk_secs} />
                  </Field>
                </div>
              </div>

              <button
                type="button"
                class="border-line bg-canvas flex w-full cursor-pointer items-center gap-2 rounded-md border px-3 py-2 text-left"
                aria-expanded={toolsAdvanced}
                onclick={() => (toolsAdvanced = !toolsAdvanced)}
              >
                <span class="text-muted w-4 shrink-0 text-center text-xs" aria-hidden="true"
                  >{toolsAdvanced ? "▼" : "▶"}</span
                >
                <span class="text-sm font-semibold">Program commands</span>
                <span class="text-muted text-xs">{configuredCommandCount} commands configured</span>
              </button>

              {#if toolsAdvanced}
                <div>
                  <h3 class="text-sm font-semibold">Commands</h3>
                  <p class="text-muted mt-1 text-xs">
                    One command template per capability. A capability only exists when its command
                    is set.
                  </p>
                  <div class="mt-2 grid gap-3 sm:grid-cols-2">
                    {#each COMMAND_CAPABILITIES as capability (capability)}
                      <Field label={capability} class="font-mono [&>span]:text-xs">
                        <input
                          id={`tool-command-${capability}`}
                          class="font-mono text-xs"
                          value={cfg.tools.commands[capability] ?? ""}
                          placeholder="(not configured)"
                          oninput={(event) => setCommand(capability, event.currentTarget.value)}
                        />
                      </Field>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          </Panel>

          <div class="flex justify-end">
            <Button variant="ghost" onclick={() => editRawYaml()}>Edit raw YAML instead</Button>
          </div>
        </div>
      {/if}
    </div>
    <div class="border-line flex flex-wrap items-center gap-2 border-t px-6 py-4">
      {#if app.dirty || apiKeyInput.trim()}
        <span class="text-warn text-sm font-medium">Unsaved changes</span>
        <Button variant="ghost" disabled={app.busy !== null} onclick={discardSettings}
          >{confirmDiscard ? "Confirm discard?" : "Discard changes"}</Button
        >
      {/if}
      <span class="flex-1"></span>
      <Button variant="ghost" onclick={() => app.closeSettings()}>Close</Button>
      <Button
        variant="primary"
        disabled={(!app.dirty && !apiKeyInput.trim()) || app.busy !== null}
        onclick={() => void saveSettings()}>Save changes</Button
      >
    </div>
  </dialog>
{/if}
