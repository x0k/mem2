<script lang="ts">
  import { api, failureText, jsonInit } from "../api";
  import { createTask } from "../task.svelte";
  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";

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
    execute: (signal: AbortSignal, payload: Record<string, string>) =>
      api<{ status: string; id: string; chunk_count: number }>("/documents", {
        ...jsonInit("POST", payload),
        signal,
      }),
    onSuccess: (out) => {
      const chunks = out.chunk_count === 1 ? "chunk" : "chunks";
      status = `${out.status}: ${out.id} · ${out.chunk_count} ${chunks}`;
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
      error = "Nothing to capture: the text is empty.";
      return;
    }
    const payload: Record<string, string> = { body, source_type: captureType };
    if (title.trim()) payload.title = title.trim();
    if (url.trim()) payload.url = url.trim();
    captureTask.run(payload);
  }
</script>

<Panel title="Capture" description="Paste text, a note, or a page you want to keep.">
  <form onsubmit={capture} class="space-y-3">
    <div class="grid gap-2 sm:grid-cols-[1fr_1.4fr_auto]">
      <input class="field" placeholder="Title" aria-label="Title" bind:value={title} />
      <input
        class="field"
        placeholder="https://source of the text (optional)"
        aria-label="Source URL"
        bind:value={url}
      />
      <select class="field-sm" aria-label="Capture source type" bind:value={captureType}>
        <option value="note">note</option>
        <option value="web">web</option>
        <option value="video">video</option>
        <option value="document">document</option>
        <option value="other">other</option>
      </select>
    </div>

    <textarea
      class="field min-h-36 resize-y"
      placeholder="Paste the text you want to keep…"
      aria-label="Text to capture"
      bind:value={body}></textarea>

    <div class="flex flex-wrap items-center gap-2">
      <Button type="submit" variant="primary" disabled={capturing}>
        {capturing ? "Capturing…" : "Capture"}
      </Button>
      {#if status}<span class="text-ok text-sm">{status}</span>{/if}
    </div>

    {#if error}<Alert variant="error">{error}</Alert>{/if}
  </form>
</Panel>
