<script lang="ts">
  import { Alert, Button, Field, Panel, Spinner } from "mem2-ui";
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
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  const OCR_MODES = [
    { value: "", label: "Automatic (default)" },
    { value: "auto", label: "Automatic" },
    { value: "force", label: "Always OCR PDFs" },
    { value: "skip", label: "Never OCR PDFs" },
  ];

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
  const CAPABILITY_LABELS: Record<string, string> = {
    extract_pdf_text: "PDF text extraction (pdftotext)",
    ocr_image: "Image OCR (tesseract)",
    ocr_pdf: "Whole-PDF OCR (ocrmypdf)",
    render_pdf_pages: "PDF page rendering (pdftoppm)",
    transcribe: "Audio transcription (Whisper)",
    fetch_subtitles: "Fetch video subtitles (yt-dlp)",
    download_audio: "Download video audio (yt-dlp)",
    extract_audio: "Extract video audio (ffmpeg)",
    extract_subtitles: "Extract embedded subtitles (ffmpeg)",
    segment_audio: "Audio segmentation (ffmpeg)",
    prepare_pdf: "PDF repair/decrypt (qpdf)",
    pre_extract: "Pre-extraction hook",
    post_capture: "Post-capture hook",
  };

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

  const CAPABILITY_PLACEHOLDERS: Record<string, string> = {
    extract_pdf_text:
      "{file} PDF path · {dir} the PDF's folder · {stem} file name without extension · text on stdout",
    ocr_image:
      "{file} image path · {dir} the image's folder · {stem} file name without extension · text on stdout",
    ocr_pdf:
      "{file} PDF path · {dir} fresh temp folder · {stem} file name without extension · must write the text sidecar {dir}/{stem}.txt",
    render_pdf_pages:
      "{file} PDF path · {dir} fresh temp folder · {stem} file name without extension · renders page images into {dir}",
    transcribe:
      "{file} audio path · {dir} the audio's folder · {stem} file name without extension · transcript on stdout or as {dir}/{stem}.txt",
    fetch_subtitles:
      "{url} video URL · {dir} fresh temp folder · {stem} video ID · writes a subtitle file into {dir}",
    download_audio:
      "{url} video URL · {dir} fresh temp folder · {stem} video ID · writes the audio file into {dir}",
    extract_audio:
      "{file} video path · {dir} fresh temp folder · {stem} file name without extension · writes the audio file into {dir}",
    extract_subtitles:
      "{file} video path · {dir} the video's folder · {stem} file name without extension · subtitles (SRT) on stdout",
    segment_audio:
      "{file} audio path · {dir} fresh temp folder · {stem} file name without extension · {secs} chunk length in seconds · writes chunk files into {dir}",
    prepare_pdf:
      "{file} PDF path · {dir} fresh temp folder · {stem} file name without extension · {password} password being tried (blank on the last attempt) · writes the prepared PDF into {dir}",
    pre_extract:
      "{file} temp copy of the source file — edit it in place · {dir} that temp folder · {stem} file name without extension",
    post_capture:
      "{file} captured file path · {dir} the file's folder · {stem} file name without extension · {external_id} stored document ID",
  };

  let toolsAdvanced = $state(false);
  let sttExpanded = $state(false);

  const ocrHint = $derived.by(() => {
    switch (app.config?.tools.ocr_mode) {
      case "force":
        return "Every PDF is OCR'd, even ones with embedded text — slower, and the OCR text is used when it succeeds. Standalone images are unchanged. Needs an OCR command below.";
      case "skip":
        return "PDFs are never OCR'd and use embedded text only, so scanned PDFs may yield no text. Standalone images are still OCR'd.";
      default:
        return "Recommended. Scanned PDFs (little embedded text) are OCR'd; PDFs that already have text keep it. Standalone images are still OCR'd. Needs an OCR command below.";
    }
  });

  const sttDetail = $derived.by(() => {
    const url = app.config?.tools.stt.url ?? "";
    return url.trim().length > 0
      ? "Configured — tried before the local transcribe command."
      : "Not configured — uses the local transcribe command only.";
  });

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
                <Button variant="secondary" disabled={app.busy !== null} onclick={testConnection}
                  ><PlugZap class="size-4 shrink-0" aria-hidden="true" />Test connection</Button
                >
              </div>
              <CheckResultsList results={app.checkResults} />
            </div>
          </Panel>

          <Panel title="General" icon={SlidersHorizontal}>
            {#if app.availableUpdate}
              <Alert variant="info" class="mb-3">
                <span class="flex flex-wrap items-center gap-2">
                  <span class="flex-1"
                    >mem2-collect {app.availableUpdate.version} is available.</span
                  >
                  <Button
                    variant="primary"
                    size="sm"
                    disabled={app.busy !== null}
                    onclick={() => app.downloadAvailableUpdate()}>Download and restart</Button
                  >
                </span>
              </Alert>
            {/if}
            <div class="grid gap-3 sm:grid-cols-2">
              <Field
                label="Default check interval"
                hint="How often sources without their own interval are checked."
              >
                <IntervalSelect label="Default check interval" bind:value={cfg.interval_secs} />
              </Field>
            </div>
          </Panel>

          <Panel title="Tools" icon={Wrench}>
            <div class="space-y-4">
              <div class="grid gap-3 sm:grid-cols-2">
                <Field label="OCR PDFs" hint={ocrHint}>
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
                  label="Speech-to-text (STT)"
                  icon={Mic}
                  detail={sttDetail}
                />
                {#if sttExpanded}
                  <p class="text-muted mt-1 text-xs">
                    Optional cloud transcription via an OpenAI-compatible API. When set, it is tried
                    first and failures fall back to the local "transcribe" program command below.
                    Leave the URL blank to disable it.
                  </p>
                  <div class="mt-2 grid gap-3 sm:grid-cols-2">
                    <Field label="API URL">
                      <input
                        bind:value={cfg.tools.stt.url}
                        placeholder="https://api.openai.com/v1/audio/transcriptions"
                      />
                    </Field>
                    <Field label="Model">
                      <input bind:value={cfg.tools.stt.model} placeholder="whisper-1" />
                    </Field>
                    <Field
                      label="API key env var"
                      hint="Name of the env var holding the STT API key — not the key itself."
                      error={envVarNameError(cfg.tools.stt.api_key_env)}
                    >
                      <input bind:value={cfg.tools.stt.api_key_env} placeholder="OPENAI_API_KEY" />
                    </Field>
                    <Field label="Language">
                      <input bind:value={cfg.tools.stt.language} placeholder="en" />
                    </Field>
                    <Field
                      label="Chunk size (MiB)"
                      error={cfg.tools.stt.chunk_mb != null &&
                      (cfg.tools.stt.chunk_mb < 1 || cfg.tools.stt.chunk_mb > 25)
                        ? "Between 1 and 25"
                        : undefined}
                    >
                      <input type="number" min="1" max="25" bind:value={cfg.tools.stt.chunk_mb} />
                    </Field>
                    <Field
                      label="Chunk duration (seconds)"
                      error={cfg.tools.stt.chunk_secs != null && cfg.tools.stt.chunk_secs < 1
                        ? "At least 1 second"
                        : undefined}
                    >
                      <input type="number" min="1" bind:value={cfg.tools.stt.chunk_secs} />
                    </Field>
                  </div>
                {/if}
              </div>

              <DisclosureButton
                bind:expanded={toolsAdvanced}
                label="Program commands"
                icon={Terminal}
                detail="{configuredCommandCount} commands configured"
              />

              {#if toolsAdvanced}
                <div>
                  <p class="text-muted mt-1 text-xs">
                    One program command per capability, on its own line. Leave a line blank to
                    disable that capability — nothing is auto-detected. Commands run without a
                    shell; the {"{placeholder}"} hints under each line are replaced per run.
                  </p>
                  <div class="mt-2 space-y-3">
                    {#each COMMAND_CAPABILITIES as capability (capability)}
                      {const Icon = $derived(CAPABILITY_ICONS[capability] ?? Terminal)}
                      {const configured = $derived(
                        (cfg.tools.commands[capability] ?? "").trim().length > 0,
                      )}
                      <div class="flex gap-3">
                        <span
                          class={[
                            "bg-canvas flex size-9 shrink-0 items-center justify-center rounded-md border",
                            configured ? "border-accent text-accent" : "border-line text-muted",
                          ]}
                          aria-hidden="true"
                        >
                          <Icon class="size-4" />
                        </span>
                        <div class="min-w-0 flex-1 space-y-1.5">
                          <label
                            for={`tool-command-${capability}`}
                            class="text-muted block text-[13px]"
                            >{CAPABILITY_LABELS[capability] ?? capability}</label
                          >
                          <input
                            id={`tool-command-${capability}`}
                            class="border-line bg-canvas text-ink w-full rounded-[7px] border px-3 py-2 font-mono text-xs"
                            value={cfg.tools.commands[capability] ?? ""}
                            placeholder={CAPABILITY_EXAMPLES[capability] ?? ""}
                            oninput={(event) => setCommand(capability, event.currentTarget.value)}
                          />
                          <p class="text-muted text-xs leading-5">
                            {CAPABILITY_PLACEHOLDERS[capability] ?? ""}
                          </p>
                        </div>
                      </div>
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
        onclick={saveSettings}>Save changes</Button
      >
    </div>
  </dialog>
{/if}
