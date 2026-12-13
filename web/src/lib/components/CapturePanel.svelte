<script lang="ts">
  import { Alert, Button, Panel } from "mem2-ui";
  import { createTask } from "mem2-ui/task.svelte.js";

  import { m } from "#lib/paraglide/messages.js";

  import { failureText } from "../api";
  import { createDocument } from "../api-client";
  import { SOURCE_TYPES, type CaptureInput } from "../types";
  interface Props {
    onCaptured?: () => void;
  }
  let { onCaptured }: Props = $props();
  let title = $state("");
  let url = $state("");
  let captureType = $state("note");
  let body = $state("");
  let status = $state("");
  let error = $state("");
  const captureTask = createTask({
    execute: (signal: AbortSignal, payload: CaptureInput) => createDocument(payload, { signal }),
    onSuccess: (out) => {
      status = m.capture_result({ status: out.status, id: out.id, count: out.chunk_count });
      error = "";
      body = "";
      onCaptured?.();
    },
    onFailure: (failure) => {
      status = "";
      error = failureText(failure);
    },
  });
  let capturing = $derived(captureTask.isProcessing);
  function capture(event?: SubmitEvent): void {
    event?.preventDefault();
    if (!body.trim()) {
      status = "";
      error = m.capture_empty_error();
      return;
    }
    const trimmedUrl = url.trim();
    // No external_id: the internal create route derives identity from the
    // canonical URL server-side, so equivalent pastes update one memory.
    const payload: CaptureInput = {
      body,
      source_type: captureType,
      title: title.trim() || undefined,
      url: trimmedUrl || undefined,
    };
    captureTask.run(payload);
  }
</script>

<Panel title={m.nav_capture()} description={m.capture_description()}>
  <form onsubmit={capture} class="space-y-3">
    <div class="grid gap-2 sm:grid-cols-[1fr_1.4fr_auto]">
      <input
        class="field"
        placeholder={m.capture_title_aria_label()}
        aria-label={m.capture_title_aria_label()}
        bind:value={title}
      />
      <input
        class="field"
        placeholder={m.capture_source_url_placeholder()}
        aria-label={m.capture_source_url_aria_label()}
        bind:value={url}
      />
      <select
        class="field-sm"
        aria-label={m.capture_source_type_aria_label()}
        bind:value={captureType}
      >
        {#each SOURCE_TYPES as sourceType (sourceType)}
          <option value={sourceType}>{sourceType}</option>
        {/each}
      </select>
    </div>
    <textarea
      class="field min-h-36 resize-y"
      placeholder={m.capture_text_placeholder()}
      aria-label={m.capture_text_aria_label()}
      bind:value={body}></textarea>
    <div class="flex flex-wrap items-center gap-2">
      <Button type="submit" variant="primary" disabled={capturing}>
        {capturing ? m.capture_capturing() : m.capture_submit()}
      </Button>
      {#if status}<span class="text-ok text-sm">{status}</span>{/if}
    </div>
    {#if error}<Alert variant="error">{error}</Alert>{/if}
  </form>
</Panel>
