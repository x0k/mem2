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
  import { tierInfo } from "#lib/tiers.ts";
  import type { DocumentBody } from "#lib/types.ts";

  import type { PageProps } from "./$types";

  let { params }: PageProps = $props();
  let id = $derived(params.id);

  const docQuery = createQuery({
    execute: (signal: AbortSignal, documentId: string) =>
      api<DocumentBody>(`/documents/${encodeURIComponent(documentId)}`, { signal }),
    deps: (): [string] => [id],
  });

  let doc = $derived(docQuery.current ?? null);
  let tier = $derived(tierInfo(doc?.storage_tier ?? "full"));
  let loading = $derived(docQuery.isProcessing);
  let loadError = $derived(docQuery.error ? failureText(docQuery.error) : "");
  let authError = $derived(
    docQuery.error?.reason === "error" && isUnauthorized(docQuery.error.error),
  );

  let tagError = $state("");

  const deleteTask = createTask({
    execute: (signal: AbortSignal) =>
      api(`/documents/${encodeURIComponent(id)}`, { method: "DELETE", signal }),
    onSuccess() {
      void goto(resolve("/"));
    },
    onFailure(failure) {
      tagError = failureText(failure);
    },
  });

  let deleting = $derived(deleteTask.isProcessing);

  const tierTask = createTask({
    execute: (signal: AbortSignal, target: "archived" | "full") =>
      api(`/documents/${encodeURIComponent(id)}/tier`, {
        ...jsonInit("POST", { tier: target }),
        signal,
      }),
    onSuccess() {
      tagError = "";
      docQuery.run(id);
    },
    onFailure(failure) {
      tagError = failureText(failure);
    },
  });

  let changingTier = $derived(tierTask.isProcessing);

  function moveTier(target: "archived" | "full"): void {
    tagError = "";
    tierTask.run(target);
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
          <span
            class={["rounded-full border px-2 py-0.5", tier.badge]}
            title={tier.description}
            aria-label={`Storage tier: ${tier.label}. ${tier.description}`}
          >
            {tier.label}
          </span>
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
      <div class="flex flex-wrap items-center gap-2">
        {#if doc.storage_tier === "full"}
          <Button onclick={() => moveTier("archived")} disabled={changingTier || deleting}>
            {changingTier ? "Archiving…" : "Archive text"}
          </Button>
        {:else if doc.storage_tier === "archived"}
          <Button onclick={() => moveTier("full")} disabled={changingTier || deleting}>
            {changingTier ? "Restoring…" : "Restore text"}
          </Button>
        {/if}
        <Button variant="danger" onclick={removeDocument} disabled={deleting || changingTier}>
          {deleting ? "Deleting…" : "Delete"}
        </Button>
      </div>
    </div>

    {#if tagError}
      <p class="text-err mt-2 text-sm">{tagError}</p>
    {/if}

    <div class="mt-4 mb-4">
      <TagChips tags={doc.tags} />
    </div>

    {#if doc.body}
      <div class="prose-body">{doc.body}</div>
    {:else}
      <p class="text-muted text-sm leading-6">
        {#if doc.storage_tier === "semantic"}
          The text is no longer stored at the {tier.label} tier; semantic search can still find this memory.
        {:else if doc.storage_tier === "stub"}
          The text is no longer stored at the {tier.label} tier; only the memory's row, tags and hashes
          remain, so its content cannot be found by search.
        {:else}
          The text is not available at the {tier.label} tier.
        {/if}
        {tier.description}
      </p>
    {/if}
  </Panel>
{/if}
