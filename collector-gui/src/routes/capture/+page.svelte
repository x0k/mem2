<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { Alert, Badge, Button, createTask, Field, Panel, Spinner, Tabs } from "mem2-ui";
  import CloudUpload from "~icons/lucide/cloud-upload";
  import FileUp from "~icons/lucide/file-up";
  import Folder from "~icons/lucide/folder";
  import Plus from "~icons/lucide/plus";
  import SettingsIcon from "~icons/lucide/settings";
  import Type from "~icons/lucide/type";
  import Upload from "~icons/lucide/upload";
  import X from "~icons/lucide/x";

  import { toolReadiness, videoSetupCommand } from "../../lib/collector/tools";
  import { errorMessage, failureMessage, getApp, plainStats } from "../../lib/store.svelte";
  import {
    capturePath,
    clientCreateDocument,
    pickDirectory,
    pickFile,
    type CaptureInput,
    type CaptureResult,
    type SourceOutcome,
  } from "../../lib/tauri";

  const app = getApp();

  const SOURCE_TYPES = ["note", "web", "video", "document", "other"] as const;
  type SourceTypeOption = (typeof SOURCE_TYPES)[number];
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
  let sourceType = $state<SourceTypeOption>("note");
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
  }

  // File mode (page-local state; nothing here goes through store tasks).
  // One card per format group: built-in groups need no tools; tool groups
  // show readiness from the shared helper (also used by the Add Source
  // wizard tiles) and deep-link to the exact Settings command field.
  const formatGroups = $derived.by<
    { label: string; detail: string; ready: boolean | null; command?: string }[]
  >(() => {
    const readiness = toolReadiness(app.config?.tools);
    return [
      { label: "Notes & text", detail: "Markdown (.md) and plain text (.txt)", ready: null },
      {
        label: "Documents",
        detail: "HTML (.html, .htm), PDFs with a text layer, EPUB, DOCX, ODT",
        ready: null,
      },
      { label: "Email", detail: ".eml messages", ready: null },
      {
        label: "YouTube Takeout",
        detail: "watch-history.json",
        ready: null,
      },
      {
        label: "Images",
        detail: "PNG, JPG, WebP, BMP, TIFF — needs OCR (tesseract)",
        ready: readiness.ocrImage,
        command: "ocr_image",
      },
      {
        label: "Scanned PDFs",
        detail: "PDFs without a text layer — needs OCR (ocrmypdf or tesseract)",
        ready: readiness.ocrPdf,
        command: "ocr_pdf",
      },
      {
        label: "Audio",
        detail: "MP3, WAV, FLAC, OGG… — needs transcription (whisper command or STT API)",
        ready: readiness.audio,
        command: "transcribe",
      },
      {
        label: "Video",
        detail: "MP4, MKV, WebM… — needs ffmpeg extraction + transcription, or subtitle extraction",
        ready: readiness.video,
        command: videoSetupCommand(app.config?.tools),
      },
    ];
  });

  let selectedPaths = $state<string[]>([]);
  let fileResults = $state<FileCaptureResult[]>([]);
  let fileDryRun = $state(false);
  let fileBusy = $state(false);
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

  async function captureFiles(): Promise<void> {
    if (selectedPaths.length === 0 || fileBusy || !app.connectionReady) return;
    fileBusy = true;
    fileError = "";
    fileResults = [];
    try {
      for (const path of [...selectedPaths]) {
        try {
          const outcome = await capturePath(path, fileDryRun);
          fileResults.push({ path, ok: true, outcome });
        } catch (err) {
          fileResults.push({ path, ok: false, error: errorMessage(err) });
        }
      }
      // Succeeded paths leave the selection (failures stay for retry);
      // on a preview run nothing was saved, so keep everything.
      if (!fileDryRun) {
        const failed = new Set(fileResults.filter((r) => !r.ok).map((r) => r.path));
        selectedPaths = selectedPaths.filter((p) => failed.has(p));
      }
    } finally {
      fileBusy = false;
    }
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

  // Native Tauri drag-and-drop (paths, not browser File objects). Guarded so
  // browser-mock dev, where there is no webview to listen on, simply has no
  // drop support instead of crashing.
  $effect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    try {
      getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "enter" || event.payload.type === "over") {
            dragging = true;
          } else if (event.payload.type === "drop") {
            dragging = false;
            addPaths(event.payload.paths);
          } else {
            dragging = false;
          }
        })
        .then((fn) => {
          if (cancelled) fn();
          else unlisten = fn;
        })
        .catch(() => {
          // Drag-and-drop is unavailable in this environment.
        });
    } catch {
      // Drag-and-drop is unavailable in this environment.
    }
    return () => {
      cancelled = true;
      unlisten?.();
    };
  });
</script>

<div class="space-y-4">
  <Tabs
    ariaLabel="Capture mode"
    bind:value={mode}
    options={[
      { value: "text", label: "Text", icon: Type },
      { value: "file", label: "File", icon: FileUp },
    ]}
  >
    {#snippet children(activeMode)}
      {#if activeMode === "text"}
        <Panel>
          <form class="space-y-3" onsubmit={capture}>
            <p class="text-muted text-sm">Paste or type anything to save it in mem2.</p>
            <div class="grid gap-3 sm:grid-cols-2">
              <Field label="Title (optional)" hint="A short name for this memory.">
                <input placeholder="Untitled note" bind:value={title} />
              </Field>
              <Field label="URL (optional)" hint="Where this came from, if anywhere.">
                <input type="url" placeholder="https://example.org/article" bind:value={url} />
              </Field>
              <Field label="Source type" hint="What kind of memory this is.">
                <select bind:value={sourceType} aria-label="Source type">
                  {#each SOURCE_TYPES as source (source)}
                    <option value={source}>{source}</option>
                  {/each}
                </select>
              </Field>
              <Field
                label="External ID (optional)"
                hint="Only needed if another app must find this exact memory again."
              >
                <input placeholder="notes/2026-12-12-idea" bind:value={externalId} />
              </Field>
            </div>
            <Field label="Body" hint="The text to remember.">
              <textarea
                class="min-h-[240px] resize-y"
                placeholder="Paste or type the text to capture…"
                bind:value={body}></textarea>
            </Field>
            <div class="flex flex-wrap items-center gap-2">
              <Button type="submit" variant="primary" disabled={!canSubmit}>
                <Plus class="size-4 shrink-0" aria-hidden="true" />{busy
                  ? "Adding…"
                  : "Add to mem2"}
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
                  {result.status} · {result.word_count} words · {result.chunk_count} chunks · {result.embedded
                    ? "embedded"
                    : "not embedded yet"}
                </span>
                <span class="flex gap-2">
                  <a
                    href={resolve("/document/[id]", { id: result.id })}
                    class="underline underline-offset-2">View document</a
                  >
                  <button
                    type="button"
                    class="cursor-pointer underline underline-offset-2"
                    onclick={captureAnother}>Add another</button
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
            aria-label="File drop area"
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
            <p class="mt-2 font-medium">Drop a file or folder here</p>
            <div class="mt-3 flex flex-wrap justify-center gap-2">
              <Button disabled={fileBusy} onclick={() => void browseForFile()}
                ><Upload class="size-4 shrink-0" aria-hidden="true" />Browse file…</Button
              >
              <Button disabled={fileBusy} onclick={() => void browseForFolder()}
                ><Folder class="size-4 shrink-0" aria-hidden="true" />Browse folder…</Button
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
                    aria-label={`Remove ${path}`}
                    onclick={() => removePath(path)}
                    ><X class="size-4 shrink-0" aria-hidden="true" />Remove</Button
                  >
                </li>
              {/each}
            </ul>
          {/if}

          {#if selectedPaths.length === 0 && fileResults.length === 0}
            <p class="text-muted mt-3 text-sm">
              No files selected yet. Drop a file or folder above, or browse for one.
            </p>
          {/if}

          <div class="mt-4 flex flex-wrap items-center gap-2">
            <Button
              variant="primary"
              disabled={selectedPaths.length === 0 || fileBusy || !app.connectionReady}
              onclick={() => void captureFiles()}
            >
              <Plus class="size-4 shrink-0" aria-hidden="true" />{fileBusy
                ? "Adding…"
                : "Add files"}
            </Button>
            <label class="text-muted flex items-center gap-1.5 text-sm">
              <input
                type="checkbox"
                class="accent-accent"
                bind:checked={fileDryRun}
                disabled={fileBusy}
              />
              Preview — don't save anything
            </label>
            {#if fileBusy}
              <span class="text-muted flex items-center gap-1.5 text-sm">
                <Spinner />
                Adding…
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
          <h3 class="text-sm font-semibold">Supported formats</h3>
          <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {#each formatGroups as fmt (fmt.label)}
              <div class="border-line bg-panel space-y-1.5 rounded-md border px-3 py-2 text-sm">
                <div class="flex items-center justify-between gap-2">
                  <span class="font-medium">{fmt.label}</span>
                  {#if fmt.ready === null}
                    <Badge variant="accent">Built-in</Badge>
                  {:else if fmt.ready}
                    <Badge variant="accent">Ready</Badge>
                  {:else}
                    <Button
                      variant="secondary"
                      size="sm"
                      onclick={() => {
                        if (fmt.command) app.openSettingsToCommand(fmt.command);
                      }}><SettingsIcon class="size-4 shrink-0" aria-hidden="true" />Set up</Button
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
