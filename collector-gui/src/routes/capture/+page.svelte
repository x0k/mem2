<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Badge, Button, Field, Panel, Spinner, Switch, Tabs } from "mem2-ui";
  import { createTask } from "mem2-ui/task.svelte.js";
  import { tick } from "svelte";
  import CloudUpload from "~icons/lucide/cloud-upload";
  import FileUp from "~icons/lucide/file-up";
  import Folder from "~icons/lucide/folder";
  import Plus from "~icons/lucide/plus";
  import SettingsIcon from "~icons/lucide/settings";
  import Type from "~icons/lucide/type";
  import Upload from "~icons/lucide/upload";
  import X from "~icons/lucide/x";

  import { gotoCollectorToolCommand } from "#lib/collector/tab";
  import { toolReadiness, videoSetupCommand, type Capability } from "#lib/collector/tools";
  import { sourceTypeLabel } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { errorMessage, failureMessage, getApp, plainStats } from "#lib/store.svelte";
  import {
    capturePath,
    clientCreateDocument,
    onPathDrop,
    pickDirectory,
    pickFile,
    SOURCE_TYPES,
    type CaptureInput,
    type CaptureResult,
    type SourceOutcome,
    type SourceType,
  } from "#lib/tauri";

  const app = getApp();

  type CaptureMode = "text" | "file";
  type FileCaptureResult =
    | { path: string; ok: true; outcome: SourceOutcome }
    | { path: string; ok: false; error: string };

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

  // File mode (page-local state; nothing here goes through store tasks).
  // One card per format group: built-in groups need no tools; tool groups
  // show readiness from the shared helper (also used by the Add Source
  // wizard tiles) and deep-link to the exact Settings command field.
  const formatGroups = $derived.by<
    { label: string; detail: string; ready: boolean | null; command?: Capability }[]
  >(() => {
    const readiness = toolReadiness(app.config?.tools);
    return [
      {
        label: m.capture_format_notes_text_label(),
        detail: m.capture_format_notes_text_detail(),
        ready: null,
      },
      {
        label: m.capture_format_documents_label(),
        detail: m.capture_format_documents_detail(),
        ready: null,
      },
      {
        label: m.capture_format_email_label(),
        detail: m.capture_format_email_detail(),
        ready: null,
      },
      {
        label: m.capture_format_youtube_takeout_label(),
        detail: m.capture_format_youtube_takeout_detail(),
        ready: null,
      },
      {
        label: m.capture_format_images_label(),
        detail: m.capture_format_images_detail(),
        ready: readiness.ocrImage,
        command: "ocr_image",
      },
      {
        label: m.capture_format_scanned_pdfs_label(),
        detail: m.capture_format_scanned_pdfs_detail(),
        ready: readiness.ocrPdf,
        command: "ocr_pdf",
      },
      {
        label: m.capture_format_audio_label(),
        detail: m.capture_format_audio_detail(),
        ready: readiness.audio,
        command: "transcribe",
      },
      {
        label: m.capture_format_video_label(),
        detail: m.capture_format_video_detail(),
        ready: readiness.video,
        command: videoSetupCommand(app.config?.tools),
      },
    ];
  });

  let selectedPaths = $state<string[]>([]);
  let fileResults = $state<FileCaptureResult[]>([]);
  let fileDryRun = $state(false);
  // File capture as a task (same pattern as text capture above): the
  // loop pushes per-file results live into fileResults; onSuccess drops
  // succeeded paths from the selection (failures stay for retry).
  const fileCaptureTask = createTask({
    timeoutMs: 3_600_000,
    execute: async (_signal: AbortSignal, paths: string[], dryRun: boolean) => {
      fileResults = [];
      for (const path of paths) {
        try {
          const outcome = await capturePath(path, dryRun);
          fileResults.push({ path, ok: true, outcome });
        } catch (err) {
          fileResults.push({ path, ok: false, error: errorMessage(err) });
        }
      }
    },
    onSuccess: (_result, _paths, dryRun) => {
      if (!dryRun) {
        const failed = new Set(fileResults.filter((r) => !r.ok).map((r) => r.path));
        selectedPaths = selectedPaths.filter((p) => failed.has(p));
      }
    },
    onFailure: (failure) => {
      fileError = failureMessage(failure);
    },
  });
  const fileBusy = $derived(fileCaptureTask.isProcessing);
  let fileError = $state("");
  let dragging = $state(false);

  function addPaths(paths: string[]): void {
    for (const path of paths) {
      if (path && !selectedPaths.includes(path)) selectedPaths.push(path);
    }
  }

  function removePath(path: string): void {
    const index = selectedPaths.indexOf(path);
    if (index >= 0) selectedPaths.splice(index, 1);
  }

  // Files dropped anywhere in the app land here via the layout's global
  // drop handler: switch to File mode, add the paths, clear the queue.
  let lastConsumedDropAt = $state(0);
  $effect(() => {
    const drop = app.captureDrop;
    if (!drop || drop.at === lastConsumedDropAt) return;
    lastConsumedDropAt = drop.at;
    mode = "file";
    addPaths(drop.paths);
    app.clearCaptureDrop();
  });

  async function browseForFile(): Promise<void> {
    fileError = "";
    try {
      const picked = await pickFile();
      if (picked) addPaths([picked]);
    } catch (err) {
      fileError = errorMessage(err);
    }
  }

  async function browseForFolder(): Promise<void> {
    fileError = "";
    try {
      const picked = await pickDirectory();
      if (picked) addPaths([picked]);
    } catch (err) {
      fileError = errorMessage(err);
    }
  }

  function captureFiles(): void {
    if (selectedPaths.length === 0 || fileBusy || !app.connectionReady) return;
    fileError = "";
    fileCaptureTask.run([...selectedPaths], fileDryRun);
  }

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
        addPaths(event.payload.paths);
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
              <Button disabled={fileBusy} onclick={() => void browseForFile()}
                ><Upload
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.capture_browse_file()}</Button
              >
              <Button disabled={fileBusy} onclick={() => void browseForFolder()}
                ><Folder
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.capture_browse_folder()}</Button
              >
            </div>
          </div>

          {#if selectedPaths.length > 0}
            <ul class="mt-3 space-y-2">
              {#each selectedPaths as path (path)}
                <li
                  class="border-line bg-panel-2/50 flex items-center gap-2 rounded-md border px-3 py-2"
                >
                  <span class="min-w-0 flex-1 truncate font-mono text-xs" title={path}>{path}</span>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={fileBusy}
                    aria-label={m.capture_remove_path({ path })}
                    onclick={() => removePath(path)}
                    ><X class="size-4 shrink-0" aria-hidden="true" />{m.capture_remove()}</Button
                  >
                </li>
              {/each}
            </ul>
          {/if}

          {#if selectedPaths.length === 0 && fileResults.length === 0}
            <p class="text-muted mt-3 text-sm">
              {m.capture_no_files_selected()}
            </p>
          {/if}

          <div class="mt-4 flex flex-wrap items-center gap-2">
            <Button
              variant="primary"
              disabled={selectedPaths.length === 0 || fileBusy || !app.connectionReady}
              onclick={captureFiles}
            >
              <Plus class="size-4 shrink-0" aria-hidden="true" />{fileBusy
                ? m.capture_adding()
                : m.capture_add_files()}
            </Button>
            <Switch
              compact
              title={m.capture_preview_label()}
              description={m.capture_preview_description()}
              bind:checked={fileDryRun}
              disabled={fileBusy}
            />
            {#if fileBusy}
              <span class="text-muted flex items-center gap-1.5 text-sm">
                <Spinner />
                {m.capture_adding()}
              </span>
            {/if}
          </div>

          {#if fileError}
            <Alert variant="error" class="mt-3">{fileError}</Alert>
          {/if}
          {#if fileResults.length > 0}
            <ul class="mt-3 space-y-2">
              {#each fileResults as fileResult (fileResult.path)}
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
        </Panel>

        <div class="mt-4 space-y-2">
          <h3 class="text-sm font-semibold">{m.capture_supported_formats()}</h3>
          <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {#each formatGroups as fmt (fmt.label)}
              <div class="border-line bg-panel space-y-1.5 rounded-md border px-3 py-2 text-sm">
                <div class="flex items-center justify-between gap-2">
                  <span class="font-medium">{fmt.label}</span>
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
              </div>
            {/each}
          </div>
        </div>
      {/if}
    {/snippet}
  </Tabs>
</div>
