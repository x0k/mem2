<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import {
    Alert,
    Badge,
    Button,
    Field,
    IconButton,
    Panel,
    SegmentedControl,
    Spinner,
    Switch,
    Tabs,
  } from "mem2-ui";
  import { createTask } from "mem2-ui/task.svelte.js";
  import { type UiIcon } from "mem2-ui/types.js";
  import { tick } from "svelte";
  import Check from "~icons/lucide/check";
  import CircleHelp from "~icons/lucide/circle-help";
  import CloudUpload from "~icons/lucide/cloud-upload";
  import FileAudio from "~icons/lucide/file-audio";
  import FileImage from "~icons/lucide/file-image";
  import FileText from "~icons/lucide/file-text";
  import FileUp from "~icons/lucide/file-up";
  import Folder from "~icons/lucide/folder";
  import Mail from "~icons/lucide/mail";
  import NotebookPen from "~icons/lucide/notebook-pen";
  import Plus from "~icons/lucide/plus";
  import ScanText from "~icons/lucide/scan-text";
  import SettingsIcon from "~icons/lucide/settings";
  import Type from "~icons/lucide/type";
  import Upload from "~icons/lucide/upload";
  import Video from "~icons/lucide/video";
  import X from "~icons/lucide/x";
  import Youtube from "~icons/lucide/youtube";

  import { gotoCollectorToolCommand } from "#lib/collector/tab";
  import { toolReadiness, videoSetupCommand, type Capability } from "#lib/collector/tools";
  import { sourceTypeLabel } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { failureMessage, getApp, plainStats } from "#lib/store.svelte";
  import {
    clientCreateDocument,
    onPathDrop,
    SOURCE_TYPES,
    type CaptureInput,
    type CaptureResult,
    type SourceType,
  } from "#lib/tauri";

  const app = getApp();

  type CaptureMode = "text" | "file";

  function newIdempotencyKey(): string {
    const uuid = globalThis.crypto?.randomUUID?.();
    if (typeof uuid === "string" && uuid) return uuid;
    return `capture-${Date.now()}-${Math.random().toString(16).slice(2)}`;
  }
  let mode = $state<CaptureMode>(page.url.searchParams.get("mode") === "file" ? "file" : "text");
  let title = $state("");
  let url = $state("");
  let sourceType = $state<SourceType>("note");
  let externalId = $state("");
  let body = $state("");
  // Generated once per form session; kept stable across retries so resubmitting
  // the same session cannot create a duplicate. "Capture another" rotates it.
  let idempotencyKey = $state(newIdempotencyKey());
  let result = $state<CaptureResult | null>(null);
  let error = $state("");

  const captureTask = createTask({
    timeoutMs: 120_000,
    execute: (_signal: AbortSignal, payload: CaptureInput, key: string) =>
      clientCreateDocument(payload, key),
    onSuccess: (out) => {
      result = out;
      error = "";
      resetTextForm();
    },
    onFailure: (failure) => {
      result = null;
      error = failureMessage(failure);
    },
  });
  const busy = $derived(captureTask.isProcessing);
  const bodyBlank = $derived(body.trim() === "");
  // Nothing should be submitted before the connection is configured; the
  // blocking setup dialog covers the UI meanwhile, but keep the button
  // honest in the brief window before it appears.
  const canSubmit = $derived(app.connectionReady && !busy && !bodyBlank);

  function capture(event: SubmitEvent): void {
    event.preventDefault();
    if (!canSubmit) return;
    error = "";
    const payload: CaptureInput = {
      body,
      title: title.trim() || null,
      url: url.trim() || null,
      external_id: externalId.trim() || null,
      source_type: sourceType,
    };
    captureTask.run(payload, idempotencyKey);
  }
  function resetTextForm(): void {
    title = "";
    url = "";
    sourceType = "note";
    externalId = "";
    body = "";
    idempotencyKey = newIdempotencyKey();
  }
  function captureAnother(): void {
    resetTextForm();
    result = null;
    error = "";
    void tick().then(() => document.getElementById("capture-body")?.focus());
  }

  // File mode state (queue, results, dry-run/fetch-subtitles toggles,
  // import task) lives in the app store so it survives navigating away
  // and back mid-import. One card per format group below: built-in
  // groups need no tools; tool groups show readiness from the shared
  // helper (also used by the Add Source wizard tiles) and deep-link to
  // the exact Settings command field.
  const formatGroups = $derived.by<
    {
      label: string;
      detail: string;
      ready: boolean | null;
      command?: Capability;
      control?: "takeout" | "ocr" | "stt";
      icon: UiIcon;
    }[]
  >(() => {
    const readiness = toolReadiness(app.config?.tools);
    return [
      {
        label: m.capture_format_notes_text_label(),
        detail: m.capture_format_notes_text_detail(),
        ready: null,
        icon: NotebookPen,
      },
      {
        label: m.capture_format_documents_label(),
        detail: m.capture_format_documents_detail(),
        ready: null,
        icon: FileText,
      },
      {
        label: m.capture_format_email_label(),
        detail: m.capture_format_email_detail(),
        ready: null,
        icon: Mail,
      },
      {
        label: m.capture_format_youtube_takeout_label(),
        detail: m.capture_format_youtube_takeout_detail(),
        ready: null,
        control: "takeout",
        icon: Youtube,
      },
      {
        label: m.capture_format_images_label(),
        detail: m.capture_format_images_detail(),
        ready: readiness.ocrImage,
        command: "ocr_image",
        icon: FileImage,
      },
      {
        label: m.capture_format_scanned_pdfs_label(),
        detail: m.capture_format_scanned_pdfs_detail(),
        ready: readiness.ocrPdf,
        command: "ocr_pdf",
        control: "ocr",
        icon: ScanText,
      },
      {
        label: m.capture_format_audio_label(),
        detail: m.capture_format_audio_detail(),
        ready: readiness.audio,
        command: "transcribe",
        control: "stt",
        icon: FileAudio,
      },
      {
        label: m.capture_format_video_label(),
        detail: m.capture_format_video_detail(),
        ready: readiness.video,
        command: videoSetupCommand(app.config?.tools),
        icon: Video,
      },
    ];
  });

  // Inline card controls write the same config fields as Collect →
  // Settings (disabled in read-only-config mode, where the config is
  // managed externally). The Takeout toggles are per-import runtime
  // choices and stay enabled either way.
  const OCR_MODES = $derived([
    { value: "", label: m.settings_ocr_mode_default() },
    { value: "auto", label: m.settings_ocr_mode_automatic() },
    { value: "force", label: m.settings_ocr_mode_always() },
    { value: "skip", label: m.settings_ocr_mode_never() },
  ]);

  function setOcrMode(value: string): void {
    const cfg = app.config;
    if (!cfg) return;
    cfg.tools ??= { stt: {}, commands: {} };
    cfg.tools.ocr_mode = value === "" ? null : value;
  }

  function setSubtitleLanguages(value: string): void {
    const cfg = app.config;
    if (!cfg) return;
    cfg.tools ??= { stt: {}, commands: {} };
    cfg.tools.subtitle_languages = value
      .split(",")
      .map((part) => part.trim())
      .filter((part) => part.length > 0);
  }

  // One segmented group for the two underlying booleans: fetch off /
  // fetch with skip-and-retry on failure / fetch with metadata
  // fallback on failure.
  type SubtitleMode = "off" | "skip" | "keep";
  function getSubtitleMode(): SubtitleMode {
    if (!app.fileCaptureOptions.fetchSubtitles) return "off";
    return app.fileCaptureOptions.fallbackMetadata ? "keep" : "skip";
  }
  function setSubtitleMode(mode: SubtitleMode): void {
    app.fileCaptureOptions.fetchSubtitles = mode !== "off";
    app.fileCaptureOptions.fallbackMetadata = mode === "keep";
  }

  function setSttLanguage(value: string): void {
    const cfg = app.config;
    if (!cfg) return;
    cfg.tools ??= { stt: {}, commands: {} };
    cfg.tools.stt ??= {};
    cfg.tools.stt.language = value || null;
  }

  let dragging = $state(false);

  // Files dropped anywhere in the app land here via the layout's global
  // drop handler: switch to File mode, add the paths, clear the queue.
  let lastConsumedDropAt = $state(0);
  $effect(() => {
    const drop = app.captureDrop;
    if (!drop || drop.at === lastConsumedDropAt) return;
    lastConsumedDropAt = drop.at;
    mode = "file";
    app.addCapturePaths(drop.paths);
    app.clearCaptureDrop();
  });

  function onDragOver(event: DragEvent): void {
    event.preventDefault();
    dragging = true;
  }

  function onDragLeave(event: DragEvent): void {
    // Moving between children of the dropzone fires dragleave with a
    // relatedTarget still inside — don't flicker the highlight.
    const current = event.currentTarget as HTMLElement | null;
    if (current && event.relatedTarget instanceof Node && current.contains(event.relatedTarget))
      return;
    dragging = false;
  }

  function onDrop(event: DragEvent): void {
    event.preventDefault();
    dragging = false;
  }

  // Native drag-and-drop (paths, not browser File objects).
  $effect(() =>
    onPathDrop((event) => {
      if (event.payload.type === "enter" || event.payload.type === "over") {
        dragging = true;
      } else if (event.payload.type === "drop") {
        dragging = false;
        app.addCapturePaths(event.payload.paths);
      } else {
        dragging = false;
      }
    }),
  );
</script>

<div class="space-y-4">
  <Tabs
    ariaLabel={m.capture_mode_aria_label()}
    bind:value={mode}
    options={[
      { value: "text", label: m.capture_mode_text(), icon: Type },
      { value: "file", label: m.capture_mode_file(), icon: FileUp },
    ]}
  >
    {#snippet children(activeMode)}
      {#if activeMode === "text"}
        <Panel>
          <form class="space-y-3" onsubmit={capture}>
            <p class="text-muted text-sm">{m.capture_intro()}</p>
            <div class="grid gap-3 sm:grid-cols-2">
              <Field label={m.capture_title_label()} hint={m.capture_title_hint()}>
                <input placeholder={m.capture_title_placeholder()} bind:value={title} />
              </Field>
              <Field label={m.capture_url_label()} hint={m.capture_url_hint()}>
                <input type="url" placeholder={m.capture_url_placeholder()} bind:value={url} />
              </Field>
              <Field label={m.capture_source_type_label()} hint={m.capture_source_type_hint()}>
                <select bind:value={sourceType} aria-label={m.capture_source_type_label()}>
                  {#each SOURCE_TYPES as source (source.value)}
                    <option value={source.value}>{sourceTypeLabel(source.value)}</option>
                  {/each}
                </select>
              </Field>
              <Field label={m.capture_external_id_label()} hint={m.capture_external_id_hint()}>
                <input placeholder={m.capture_external_id_placeholder()} bind:value={externalId} />
              </Field>
            </div>
            <Field label={m.capture_body_label()} hint={m.capture_body_hint()}>
              <textarea
                id="capture-body"
                class="min-h-[240px] resize-y"
                placeholder={m.capture_body_placeholder()}
                bind:value={body}></textarea>
            </Field>
            <div class="flex flex-wrap items-center gap-2">
              <Button type="submit" variant="primary" disabled={!canSubmit}>
                <Plus class="size-4 shrink-0" aria-hidden="true" />{busy
                  ? m.capture_adding()
                  : m.capture_add_to_mem2()}
              </Button>
            </div>
          </form>

          {#if error}
            <Alert variant="error" class="mt-3">{error}</Alert>
          {/if}
          {#if result}
            <Alert variant="success" class="mt-3">
              <span class="flex flex-wrap items-center gap-x-3 gap-y-2">
                <span>
                  {m.capture_result_summary({
                    status: result.status,
                    wordCount: result.word_count,
                    chunkCount: result.chunk_count,
                    embeddedState: result.embedded
                      ? m.capture_result_embedded()
                      : m.capture_result_not_embedded_yet(),
                  })}
                </span>
                <span class="flex gap-2">
                  <a
                    href={resolve("/document/[id]", { id: result.id })}
                    class="underline underline-offset-2">{m.capture_view_document()}</a
                  >
                  <button
                    type="button"
                    class="cursor-pointer underline underline-offset-2"
                    onclick={captureAnother}>{m.capture_add_another()}</button
                  >
                </span>
              </span>
            </Alert>
          {/if}
        </Panel>
      {:else}
        <Panel>
          <div
            role="region"
            aria-label={m.capture_file_drop_area_aria_label()}
            class={[
              "rounded-lg border border-dashed p-10 text-center",
              dragging ? "border-accent bg-accent-soft" : "border-line bg-canvas",
            ]}
            ondragover={onDragOver}
            ondragenter={onDragOver}
            ondragleave={onDragLeave}
            ondrop={onDrop}
          >
            <CloudUpload class="text-muted mx-auto size-8" aria-hidden="true" />
            <p class="mt-2 font-medium">{m.capture_file_drop_heading()}</p>
            <div class="mt-3 flex flex-wrap justify-center gap-2">
              <Button disabled={app.fileBusy} onclick={() => app.browseCaptureFile()}
                ><Upload
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.capture_browse_file()}</Button
              >
              <Button disabled={app.fileBusy} onclick={() => app.browseCaptureFolder()}
                ><Folder
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.capture_browse_folder()}</Button
              >
            </div>
          </div>

          {#if app.fileCapturePaths.length > 0}
            <ul class="mt-3 space-y-2">
              {#each app.fileCapturePaths as path (path)}
                {@const result = app.fileCaptureResults.find((r) => r.path === path)}
                <li
                  class="border-line bg-panel-2/50 flex items-center gap-2 rounded-md border px-3 py-2"
                  class:opacity-60={result?.ok}
                >
                  {#if path === app.fileCaptureCurrentPath}
                    <Spinner />
                  {:else if result?.ok}
                    <Check class="text-accent size-4 shrink-0" aria-hidden="true" />
                  {:else if result}
                    <X class="text-err size-4 shrink-0" aria-hidden="true" />
                  {/if}
                  <span class="min-w-0 flex-1 truncate font-mono text-xs" title={path}>{path}</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={app.fileBusy}
                    aria-label={m.capture_remove_path({ path })}
                    onclick={() => app.removeCapturePath(path)}
                    ><X class="size-4 shrink-0" aria-hidden="true" />{m.capture_remove()}</Button
                  >
                </li>
              {/each}
            </ul>
          {/if}

          {#if app.fileCapturePaths.length === 0 && app.fileCaptureResults.length === 0}
            <p class="text-muted mt-3 text-sm">
              {m.capture_no_files_selected()}
            </p>
          {/if}

          <div class="mt-4 flex flex-wrap items-center gap-2">
            <Button
              variant="primary"
              disabled={app.fileCapturePaths.length === 0 || app.fileBusy || !app.connectionReady}
              onclick={() => app.doCaptureFiles()}
            >
              <Plus class="size-4 shrink-0" aria-hidden="true" />{app.fileBusy
                ? m.capture_adding()
                : m.capture_add_files()}
            </Button>
            <Switch
              compact
              title={m.capture_preview_label()}
              description={m.capture_preview_description()}
              bind:checked={app.fileCaptureOptions.dryRun}
              disabled={app.fileBusy}
            />
            {#if app.fileBusy}
              {@const currentIndex = app.fileCapturePaths.indexOf(app.fileCaptureCurrentPath ?? "")}
              <span class="text-muted flex items-center gap-1.5 text-sm">
                <Spinner />
                {currentIndex >= 0
                  ? m.capture_importing_file({
                      current: currentIndex + 1,
                      total: app.fileCapturePaths.length,
                    })
                  : m.capture_adding()}
              </span>
              <Button variant="secondary" size="sm" onclick={() => app.doCancelCaptureFiles()}>
                <X class="size-4 shrink-0" aria-hidden="true" />{m.capture_cancel_import()}
              </Button>
            {/if}
          </div>

          {#if app.fileCaptureError}
            <Alert variant="error" class="mt-3">{app.fileCaptureError}</Alert>
          {/if}
          {#if app.fileCaptureResults.length > 0}
            <ul class="mt-3 space-y-2">
              {#each app.fileCaptureResults as fileResult (fileResult.path)}
                <li class="flex flex-wrap items-center gap-2 text-sm">
                  {#if fileResult.ok}
                    <span class="font-medium">{fileResult.outcome.source}</span>
                    <span class="text-muted text-xs">{plainStats(fileResult.outcome.stats)}</span>
                    <span
                      class="text-muted min-w-0 truncate font-mono text-xs"
                      title={fileResult.path}>{fileResult.path}</span
                    >
                  {:else}
                    <span class="min-w-0 truncate font-mono text-xs" title={fileResult.path}
                      >{fileResult.path}</span
                    >
                    <span class="text-err">{fileResult.error}</span>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}

          {#if app.fileBusy && app.logLines.length > 0}
            <h4 class="mt-4 text-sm font-semibold">{m.capture_recent_logs()}</h4>
            <pre
              class="border-line bg-panel-2/50 mt-2 max-h-40 overflow-auto rounded-md border p-2 font-mono text-xs leading-5">{app.logLines
                .slice(-8)
                .join("\n")}</pre>
          {/if}
        </Panel>

        <div class="mt-4 space-y-2">
          <h3 class="text-sm font-semibold">{m.capture_supported_formats()}</h3>
          <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {#each formatGroups as fmt (fmt.label)}
              {@const Icon = fmt.icon}
              <div class="border-line bg-panel space-y-1.5 rounded-md border px-3 py-2 text-sm">
                <div class="flex items-center justify-between gap-2">
                  <span class="flex items-center gap-1.5 font-medium">
                    <Icon class="text-muted size-4 shrink-0" aria-hidden="true" />
                    {fmt.label}
                  </span>
                  {#if fmt.ready === null}
                    <Badge variant="accent">{m.capture_format_built_in()}</Badge>
                  {:else if fmt.ready}
                    <Badge variant="accent">{m.capture_format_ready()}</Badge>
                  {:else}
                    <Button
                      variant="secondary"
                      size="sm"
                      onclick={() => {
                        if (fmt.command) gotoCollectorToolCommand(fmt.command);
                      }}
                      ><SettingsIcon
                        class="size-4 shrink-0"
                        aria-hidden="true"
                      />{m.capture_format_setup()}</Button
                    >
                  {/if}
                </div>
                <p class="text-muted">{fmt.detail}</p>
                {#if fmt.control === "takeout"}
                  <div class="space-y-2 pt-1">
                    <div class="flex items-center justify-between gap-2">
                      <span class="text-muted text-[13px]">
                        {m.capture_fetch_subtitles_label()}
                      </span>
                      <IconButton
                        title={m.capture_format_takeout_options_hint()}
                        aria-label={m.capture_format_takeout_options_hint()}
                      >
                        <CircleHelp class="size-4" aria-hidden="true" />
                      </IconButton>
                    </div>
                    <SegmentedControl
                      variant="field"
                      class="w-full [&>button]:flex-1"
                      ariaLabel={m.capture_fetch_subtitles_label()}
                      options={[
                        {
                          value: "off",
                          label: m.capture_format_takeout_mode_off_label(),
                          title: m.capture_format_takeout_mode_off_hint(),
                        },
                        {
                          value: "skip",
                          label: m.capture_format_takeout_mode_skip_label(),
                          title: m.capture_format_takeout_mode_skip_hint(),
                        },
                        {
                          value: "keep",
                          label: m.capture_format_takeout_mode_keep_label(),
                          title: m.capture_format_takeout_mode_keep_hint(),
                        },
                      ]}
                      bind:value={getSubtitleMode, setSubtitleMode}
                      disabled={app.fileBusy}
                    />
                    <div>
                      <div class="flex items-center justify-between gap-2">
                        <span class="text-muted text-[13px]">
                          {m.settings_subtitle_languages_label()}
                        </span>
                        <IconButton
                          title={m.settings_subtitle_languages_hint()}
                          aria-label={m.settings_subtitle_languages_hint()}
                        >
                          <CircleHelp class="size-4" aria-hidden="true" />
                        </IconButton>
                      </div>
                      <input
                        class="border-line bg-canvas text-ink mt-1.5 w-full min-w-0 rounded-[7px] border px-3 py-2 text-sm"
                        value={(app.config?.tools.subtitle_languages ?? ["en", "ru"]).join(", ")}
                        placeholder="en, ru"
                        disabled={app.configReadOnly}
                        onchange={(event) => setSubtitleLanguages(event.currentTarget.value)}
                      />
                    </div>
                  </div>
                {:else if fmt.control === "ocr"}
                  <div class="pt-1">
                    <Field label={m.settings_ocr_pdfs_label()}>
                      <select
                        value={app.config?.tools.ocr_mode ?? ""}
                        disabled={app.configReadOnly}
                        onchange={(event) => setOcrMode(event.currentTarget.value)}
                      >
                        {#each OCR_MODES as mode (mode.value)}
                          <option value={mode.value}>{mode.label}</option>
                        {/each}
                      </select>
                    </Field>
                  </div>
                {:else if fmt.control === "stt"}
                  <div class="pt-1">
                    <Field label={m.capture_format_stt_language_label()}>
                      <input
                        value={app.config?.tools.stt.language ?? ""}
                        placeholder="en"
                        disabled={app.configReadOnly}
                        oninput={(event) => setSttLanguage(event.currentTarget.value)}
                      />
                    </Field>
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        </div>
      {/if}
    {/snippet}
  </Tabs>
</div>
