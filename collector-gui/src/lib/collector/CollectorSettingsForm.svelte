<script lang="ts">
  import { page } from "$app/state";
  import { Button, Field, Panel, Spinner } from "mem2-ui";
  import { tick } from "svelte";
  import Mic from "~icons/lucide/mic";
  import Terminal from "~icons/lucide/terminal";
  import Wrench from "~icons/lucide/wrench";

  import IntervalSelect from "#lib/collector/IntervalSelect.svelte";
  import { gotoCollectorSettings } from "#lib/collector/tab";
  import { envVarNameError } from "#lib/collector/tools";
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

  const OCR_HINTS = $derived<Record<string, string>>({
    "": m.settings_ocr_hint_scans_only(),
    auto: m.settings_ocr_hint_scans_only(),
    force: m.settings_ocr_hint_force(),
    skip: m.settings_ocr_hint_skip(),
  });
  const ocrHint = $derived(OCR_HINTS[app.config?.tools.ocr_mode ?? ""] ?? OCR_HINTS[""]);

  function setCommand(name: string, value: string): void {
    if (!app.config) return;
    app.config.tools ??= { stt: {}, commands: {} };
    app.config.tools.commands ??= {};
    if (value) app.config.tools.commands[name] = value;
    else delete app.config.tools.commands[name];
  }

  // Deep link (`?focus=<command>` from the source/capture setup hints):
  // scroll the command input into view and focus it once the DOM has
  // updated. Clearing the param makes this effect re-run as a no-op,
  // so it cannot loop.
  $effect(() => {
    const focus = page.url.searchParams.get("focus");
    if (!focus || !app.config) return;
    void tick().then(() => {
      const el = document.getElementById(`tool-command-${focus}`);
      el?.scrollIntoView({ block: "center" });
      el?.focus();
      gotoCollectorSettings("form");
    });
  });
</script>

{#if !app.config}
  <Panel>
    {#if app.loadFailed}
      <p class="text-err text-sm">{m.sources_load_failed()}</p>
      <Button class="mt-2" onclick={() => app.retryLoad()}>{m.sources_retry()}</Button>
    {:else}
      <p class="text-muted flex items-center gap-2 text-sm">
        <Spinner />
        {m.sources_loading_config()}
      </p>
    {/if}
  </Panel>
{:else}
  {const cfg = $derived(app.config)}
  <div class="min-h-0 flex-1 space-y-4 overflow-y-auto">
    <Panel
      title={m.settings_default_check_interval_label()}
      description={m.settings_default_check_interval_hint()}
    >
      <IntervalSelect
        label={m.settings_default_check_interval_label()}
        bind:value={cfg.interval_secs}
      />
    </Panel>

    <Panel title={m.settings_tools_title()} icon={Wrench}>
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
    </Panel>

    <Panel title={m.settings_stt_title()} icon={Mic} description={m.settings_stt_description()}>
      <div class="grid gap-4 sm:grid-cols-2">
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
    </Panel>

    <Panel
      title={m.settings_commands_title()}
      icon={Terminal}
      description={m.settings_commands_description()}
    >
      <div class="space-y-8">
        {#each COMMAND_CAPABILITIES as capability (capability)}
          {const configured = $derived((cfg.tools.commands[capability] ?? "").trim().length > 0)}
          <div>
            <div class="flex items-center gap-1.5">
              <label for={`tool-command-${capability}`} class="text-muted text-[13px]"
                >{CAPABILITY_LABELS[capability] ?? capability}</label
              >
              {#if !configured}
                <Button
                  variant="ghost"
                  size="sm"
                  class="ml-auto"
                  onclick={() => {
                    setCommand(capability, CAPABILITY_EXAMPLES[capability] ?? "");
                    document.getElementById(`tool-command-${capability}`)?.focus();
                  }}>{m.collector_settings_use_example()}</Button
                >
              {/if}
            </div>
            <input
              id={`tool-command-${capability}`}
              class="border-line bg-canvas text-ink placeholder:text-ink/65 mt-1.5 w-full min-w-0 rounded-[7px] border px-3 py-2.5 font-mono text-sm"
              value={cfg.tools.commands[capability] ?? ""}
              placeholder={CAPABILITY_EXAMPLES[capability] ?? ""}
              oninput={(event) => setCommand(capability, event.currentTarget.value)}
            />
            <ul class="text-muted mt-1.5 list-disc space-y-0.5 pl-4 text-xs leading-5">
              {#each (CAPABILITY_PLACEHOLDERS[capability] ?? "").split(" · ") as part (part)}
                <li>{part}</li>
              {/each}
            </ul>
          </div>
        {/each}
      </div>
    </Panel>
  </div>
{/if}
