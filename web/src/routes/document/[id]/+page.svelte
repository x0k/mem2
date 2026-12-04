<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";

  import { api, failureText, isUnauthorized, jsonInit } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Button from "#lib/components/Button.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import TagChips from "#lib/components/TagChips.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { formatDateTime } from "#lib/format.ts";
  import { createQuery, createTask } from "#lib/task.svelte.ts";
  import type { DocumentBody, Tag } from "#lib/types.ts";

  import type { PageProps } from "./$types";

  let { params }: PageProps = $props();
  let id = $derived(params.id);

  const docQuery = createQuery({
    execute: (signal: AbortSignal, documentId: string) =>
      api<DocumentBody>(`/documents/${encodeURIComponent(documentId)}`, { signal }),
    deps: (): [string] => [id],
  });

  let doc = $derived(docQuery.current ?? null);
  let loading = $derived(docQuery.isProcessing);
  let loadError = $derived(docQuery.error ? failureText(docQuery.error) : "");
  let authError = $derived(
    docQuery.error?.reason === "error" && isUnauthorized(docQuery.error.error),
  );

  let newTag = $state("");
  let tagError = $state("");

  const addTagTask = createTask({
    execute: (signal: AbortSignal, label: string) =>
      api(`/documents/${encodeURIComponent(id)}/tags`, {
        ...jsonInit("POST", { label }),
        signal,
      }),
    onSuccess() {
      newTag = "";
      tagError = "";
      docQuery.run(id);
    },
    onFailure (failure) {
      tagError = failureText(failure);
    },
  });

  const removeTagTask = createTask({
    execute (signal: AbortSignal, tag: Tag)  {
      const params = new URLSearchParams({ kind: tag.kind, label: tag.label });
      return api(`/documents/${encodeURIComponent(id)}/tags?${params.toString()}`, {
        method: "DELETE",
        signal,
      });
    },
    onSuccess () {
      docQuery.run(id)
    },
    onFailure (failure) {
      tagError = failureText(failure);
    },
  });

  const deleteTask = createTask({
    execute: (signal: AbortSignal) =>
      api(`/documents/${encodeURIComponent(id)}`, { method: "DELETE", signal }),
    onSuccess ()  {
      void goto(resolve("/"));
    },
    onFailure (failure) {
      tagError = failureText(failure);
    },
  });

  let savingTag = $derived(addTagTask.isProcessing);
  let deleting = $derived(deleteTask.isProcessing);

  function addTag(event?: SubmitEvent): void {
    event?.preventDefault();
    const label = newTag.trim();
    if (!label) return;
    tagError = "";
    addTagTask.run(label);
  }

  function removeTag(tag: Tag): void {
    tagError = "";
    removeTagTask.run(tag);
  }

  async function removeDocument(): Promise<void> {
    if (!doc) return;
    const label = doc.title || doc.id;
    const confirmed = await askConfirm(`Delete “${label}” from mem2?`, {
      title: "Delete memory",
      confirmLabel: "Delete",
      danger: true,
    });
    if (!confirmed) return;
    tagError = "";
    deleteTask.run();
  }
</script>

<div class="mb-4 text-sm">
  <a href={resolve("/")}>← back to search</a>
</div>

{#if loadError}
  <Alert variant="error">
    {loadError}
    {#if authError}
      · <a href={resolve("/account")}>open Account</a>
    {/if}
  </Alert>
{:else if loading && !doc}
  <p class="text-muted text-sm">loading…</p>
{:else if doc}
  <Panel>
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h1 class="text-lg font-semibold wrap-break-word">
          {#if doc.url}
            <a href={doc.url} rel="external noreferrer noopener" target="_blank"
              >{doc.title || doc.url}</a
            >
          {:else}
            {doc.title || doc.id}
          {/if}
        </h1>
        <div class="text-muted mt-2 flex flex-wrap items-center gap-1.5 text-xs">
          <span class="border-line rounded-full border px-2 py-0.5">{doc.source_type}</span>
          {#if doc.domain}
            <span class="border-line rounded-full border px-2 py-0.5">{doc.domain}</span>
          {/if}
          <span class="border-line rounded-full border px-2 py-0.5">
            {formatDateTime(doc.captured_at)}
          </span>
          <span class="border-line rounded-full border px-2 py-0.5">{doc.word_count} words</span>
          <span class="border-line rounded-full border px-2 py-0.5">
            {doc.embedded_count}/{doc.chunk_count} embedded
          </span>
          {#if !doc.embedded}
            <span class="border-warn/40 text-warn rounded-full border px-2 py-0.5">
              not fully embedded
            </span>
          {/if}
        </div>
      </div>
      <Button variant="danger" onclick={removeDocument} disabled={deleting}>
        {deleting ? "Deleting…" : "Delete"}
      </Button>
    </div>

    <div class="mt-4">
      <TagChips tags={doc.tags} onremove={removeTag} />
    </div>

    <form onsubmit={addTag} class="mt-2 mb-4 flex flex-wrap items-center gap-2">
      <input
        class="field-sm"
        placeholder="add a manual tag"
        bind:value={newTag}
        aria-label="manual tag"
      />
      <Button type="submit" size="sm" disabled={savingTag}>
        {savingTag ? "Adding…" : "Add tag"}
      </Button>
      {#if tagError}<span class="text-err text-sm">{tagError}</span>{/if}
    </form>

    <div class="prose-body">{doc.body}</div>
  </Panel>
{/if}
