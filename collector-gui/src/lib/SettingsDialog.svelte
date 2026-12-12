<script lang="ts">
  import { Alert, Button, Field, LanguageToggle, PanelHead, Spinner, ThemeToggle } from "mem2-ui";
  import { type UiIcon } from "mem2-ui/types.js";
  import { tick } from "svelte";
  import AudioLines from "~icons/lucide/audio-lines";
  import Captions from "~icons/lucide/captions";
  import Download from "~icons/lucide/download";
  import FileAudio from "~icons/lucide/file-audio";
  import FileInput from "~icons/lucide/file-input";
  import FileKey from "~icons/lucide/file-key";
  import FileScan from "~icons/lucide/file-scan";
  import FileText from "~icons/lucide/file-text";
  import Images from "~icons/lucide/images";
  import Mic from "~icons/lucide/mic";
  import PlugZap from "~icons/lucide/plug-zap";
  import ScanText from "~icons/lucide/scan-text";
  import Scissors from "~icons/lucide/scissors";
  import Server from "~icons/lucide/server";
  import SlidersHorizontal from "~icons/lucide/sliders-horizontal";
  import Terminal from "~icons/lucide/terminal";
  import TextSelect from "~icons/lucide/text-select";
  import Webhook from "~icons/lucide/webhook";
  import Wrench from "~icons/lucide/wrench";
  import X from "~icons/lucide/x";

  import CheckResultsList from "#lib/collector/CheckResultsList.svelte";
  import DisclosureButton from "#lib/collector/DisclosureButton.svelte";
  import IntervalSelect from "#lib/collector/IntervalSelect.svelte";
  import { gotoCollectorTab } from "#lib/collector/tab";
  import { envVarNameError } from "#lib/collector/tools";
  import { modalDialog } from "#lib/modal";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  const OCR_MODES = $derived([
    { value: "", label: m.settings_ocr_mode_default() },
    { value: "auto", label: m.settings_ocr_mode_automatic() },
    { value: "force", label: m.settings_ocr_mode_always() },
    { value: "skip", label: m.settings_ocr_mode_never() },
  ]);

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

  // Plain labels for the raw capability keys above.
  const CAPABILITY_LABELS = $derived<Record<string, string>>({
    extract_pdf_text: m.settings_capability_extract_pdf_text_label(),
    ocr_image: m.settings_capability_ocr_image_label(),
    ocr_pdf: m.settings_capability_ocr_pdf_label(),
    render_pdf_pages: m.settings_capability_render_pdf_pages_label(),
    transcribe: m.settings_capability_transcribe_label(),
    fetch_subtitles: m.settings_capability_fetch_subtitles_label(),
    download_audio: m.settings_capability_download_audio_label(),
    extract_audio: m.settings_capability_extract_audio_label(),
    extract_subtitles: m.settings_capability_extract_subtitles_label(),
    segment_audio: m.settings_capability_segment_audio_label(),
    prepare_pdf: m.settings_capability_prepare_pdf_label(),
    pre_extract: m.settings_capability_pre_extract_label(),
    post_capture: m.settings_capability_post_capture_label(),
  });

  const CAPABILITY_ICONS: Record<string, UiIcon> = {
    extract_pdf_text: FileText,
    ocr_image: ScanText,
    ocr_pdf: FileScan,
    render_pdf_pages: Images,
    transcribe: AudioLines,
    fetch_subtitles: Captions,
    download_audio: Download,
    extract_audio: FileAudio,
    extract_subtitles: TextSelect,
    segment_audio: Scissors,
    prepare_pdf: FileKey,
    pre_extract: FileInput,
    post_capture: Webhook,
  };

  const CAPABILITY_EXAMPLES: Record<string, string> = {
    extract_pdf_text: "pdftotext -layout {file} -",
    ocr_image: "tesseract {file} stdout",
    ocr_pdf: "ocrmypdf --skip-text {file} {dir}/{stem}-ocr.pdf --sidecar {dir}/{stem}.txt",
    render_pdf_pages: "pdftoppm -png -r 250 {file} {dir}/page",
    transcribe: "whisper {file} --model base --output_format txt --output_dir {dir}",
    fetch_subtitles:
      "yt-dlp --skip-download --write-auto-subs --write-subs --sub-langs en.* --sub-format vtt --output {dir}/{stem} {url}",
    download_audio: "yt-dlp -x --audio-format wav --audio-quality 0 -o {dir}/{stem}.%(ext)s {url}",
    extract_audio:
      "ffmpeg -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 {dir}/{stem}.wav",
    extract_subtitles: "ffmpeg -nostats -loglevel error -i {file} -map 0:s:0 -f srt -",
    segment_audio:
      "ffmpeg -y -nostats -loglevel error -i {file} -vn -ac 1 -ar 16000 -f segment -segment_time {secs} -segment_format wav {dir}/{stem}-%03d.wav",
    prepare_pdf: "qpdf --password={password} {file} {dir}/{stem}-prepared.pdf",
    pre_extract: "my-preprocess {file}",
    post_capture: "my-hook {file} {external_id}",
  };

  const CAPABILITY_PLACEHOLDERS = $derived<Record<string, string>>({
    extract_pdf_text: m.settings_capability_extract_pdf_text_help(),
    ocr_image: m.settings_capability_ocr_image_help(),
    ocr_pdf: m.settings_capability_ocr_pdf_help(),
    render_pdf_pages: m.settings_capability_render_pdf_pages_help(),
    transcribe: m.settings_capability_transcribe_help(),
    fetch_subtitles: m.settings_capability_fetch_subtitles_help(),
    download_audio: m.settings_capability_download_audio_help(),
    extract_audio: m.settings_capability_extract_audio_help(),
    extract_subtitles: m.settings_capability_extract_subtitles_help(),
    segment_audio: m.settings_capability_segment_audio_help(),
    prepare_pdf: m.settings_capability_prepare_pdf_help(),
    pre_extract: m.settings_capability_pre_extract_help(),
    post_capture: m.settings_capability_post_capture_help(),
  });

  let toolsAdvanced = $state(false);
  let sttExpanded = $state(false);

  const OCR_HINTS = $derived<Record<string, string>>({
    "": m.settings_ocr_hint_scans_only(),
    auto: m.settings_ocr_hint_scans_only(),
    force: m.settings_ocr_hint_force(),
    skip: m.settings_ocr_hint_skip(),
  });
  const ocrHint = $derived(OCR_HINTS[app.config?.tools.ocr_mode ?? ""] ?? OCR_HINTS[""]);

  const sttDetail = $derived.by(() => {
    const url = app.config?.tools.stt.url ?? "";
    return url.trim().length > 0
      ? m.settings_stt_configured_detail()
      : m.settings_stt_not_configured_detail();
  });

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

  // On open: reset the armed Discard confirmation, and when aimed at
  // one program command (deep link), expand the section and focus its
  // input once the DOM has updated. Clearing the pending focus makes
  // this effect re-run as a no-op, so it cannot loop.
  $effect(() => {
    if (!app.settingsOpen) return;
    confirmDiscard = false;
    const name = app.settingsFocusCommand;
    if (!name) return;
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
                  <input bind:value={cfg.server.url} placeholder="http://127.0.0.1:8799" />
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
                <Field
                  label={m.settings_default_check_interval_label()}
                  hint={m.settings_default_check_interval_hint()}
                >
                  <IntervalSelect
                    label={m.settings_default_check_interval_label()}
                    bind:value={cfg.interval_secs}
                  />
                </Field>
              </div>
            </div>
          </section>

          <section>
            <PanelHead title={m.settings_tools_title()} icon={Wrench} />
            <div class="mt-4 space-y-5">
              <div class="grid gap-4 sm:grid-cols-2">
                <Field label={m.settings_ocr_pdfs_label()} hint={ocrHint}>
                  <select
                    value={cfg.tools.ocr_mode ?? ""}
                    onchange={(event) => {
                      const value = event.currentTarget.value;
                      cfg.tools.ocr_mode = value === "" ? null : value;
                    }}
                  >
                    {#each OCR_MODES as mode (mode.value)}
                      <option value={mode.value}>{mode.label}</option>
                    {/each}
                  </select>
                </Field>
              </div>

              <div>
                <DisclosureButton
                  bind:expanded={sttExpanded}
                  label={m.settings_stt_title()}
                  icon={Mic}
                  detail={sttDetail}
                />
                {#if sttExpanded}
                  <p class="text-muted mt-1 text-xs">
                    {m.settings_stt_description()}
                  </p>
                  <div class="mt-2 grid gap-4 sm:grid-cols-2">
                    <Field label={m.settings_stt_api_url_label()}>
                      <input
                        bind:value={cfg.tools.stt.url}
                        placeholder="https://api.openai.com/v1/audio/transcriptions"
                      />
                    </Field>
                    <Field label={m.settings_stt_model_label()}>
                      <input bind:value={cfg.tools.stt.model} placeholder="whisper-1" />
                    </Field>
                    <Field
                      label={m.settings_stt_api_key_env_label()}
                      hint={m.settings_stt_api_key_env_hint()}
                      error={envVarNameError(cfg.tools.stt.api_key_env)}
                    >
                      <input bind:value={cfg.tools.stt.api_key_env} placeholder="OPENAI_API_KEY" />
                    </Field>
                    <Field label={m.settings_stt_language_label()}>
                      <input bind:value={cfg.tools.stt.language} placeholder="en" />
                    </Field>
                    <Field
                      label={m.settings_stt_chunk_size_label()}
                      error={cfg.tools.stt.chunk_mb != null &&
                      (cfg.tools.stt.chunk_mb < 1 || cfg.tools.stt.chunk_mb > 25)
                        ? m.settings_stt_chunk_size_error()
                        : undefined}
                    >
                      <input type="number" min="1" max="25" bind:value={cfg.tools.stt.chunk_mb} />
                    </Field>
                    <Field
                      label={m.settings_stt_chunk_duration_label()}
                      error={cfg.tools.stt.chunk_secs != null && cfg.tools.stt.chunk_secs < 1
                        ? m.settings_stt_chunk_duration_error()
                        : undefined}
                    >
                      <input type="number" min="1" bind:value={cfg.tools.stt.chunk_secs} />
                    </Field>
                  </div>
                {/if}
              </div>

              <DisclosureButton
                bind:expanded={toolsAdvanced}
                label={m.settings_commands_title()}
                icon={Terminal}
                detail={m.settings_commands_configured_count({ count: configuredCommandCount })}
              />

              {#if toolsAdvanced}
                <div>
                  <p class="text-muted mt-3 text-xs">
                    {m.settings_commands_description()}
                  </p>
                  <div class="mt-4 space-y-8">
                    {#each COMMAND_CAPABILITIES as capability (capability)}
                      {const Icon = $derived(CAPABILITY_ICONS[capability] ?? Terminal)}
                      {const configured = $derived(
                        (cfg.tools.commands[capability] ?? "").trim().length > 0,
                      )}
                      <div>
                        <label
                          for={`tool-command-${capability}`}
                          class="text-ink flex items-center gap-1.5 text-sm font-medium"
                          ><Icon
                            class={`size-4 shrink-0 ${configured ? "text-accent" : "text-muted"}`}
                            aria-hidden="true"
                          />{CAPABILITY_LABELS[capability] ?? capability}</label
                        >
                        <input
                          id={`tool-command-${capability}`}
                          class="border-line bg-canvas text-ink placeholder:text-ink/65 mt-1.5 w-full min-w-0 rounded-[7px] border px-3 py-2.5 font-mono text-sm"
                          value={cfg.tools.commands[capability] ?? ""}
                          placeholder={CAPABILITY_EXAMPLES[capability] ?? ""}
                          oninput={(event) => setCommand(capability, event.currentTarget.value)}
                        />
                        <p class="text-muted mt-2 text-[13px] leading-5">
                          {CAPABILITY_PLACEHOLDERS[capability] ?? ""}
                        </p>
                      </div>
                    {/each}
                  </div>
                </div>
              {/if}
            </div>
          </section>

          <div class="flex justify-end">
            <Button variant="ghost" onclick={() => editRawYaml()}
              >{m.settings_edit_raw_yaml()}</Button
            >
          </div>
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
        disabled={(!app.dirty && !apiKeyInput.trim()) || app.busy !== null}
        onclick={saveSettings}>{m.settings_save_changes()}</Button
      >
    </div>
  </dialog>
{/if}
