<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";

  import { api, failureText, isUnauthorized, jsonInit } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Badge from "#lib/components/Badge.svelte";
  import Button from "#lib/components/Button.svelte";
  import DocumentBody from "#lib/components/DocumentBody.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import TagChips from "#lib/components/TagChips.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { formatDateTime } from "#lib/format.ts";
  import { firstMatchRange } from "#lib/highlight.ts";
  import { createQuery, createTask } from "#lib/task.svelte.ts";
  import { tierInfo } from "#lib/tiers.ts";
  import type { DocumentBody as DocumentDetail } from "#lib/types.ts";

  import type { PageProps } from "./$types";

  let { params }: PageProps = $props();
  let id = $derived(params.id);
  /// Search terms passed by the result card, so the body can mark and scroll.
  let highlightQuery = $derived(page.url.searchParams.get("highlight")?.trim() ?? "");

  const docQuery = createQuery({
    execute: (signal: AbortSignal, documentId: string) =>
      api<DocumentDetail>(`/documents/${encodeURIComponent(documentId)}`, { signal }),
    deps: (): [string] => [id],
  });

  let doc = $derived(docQuery.current ?? null);
  let tier = $derived(tierInfo(doc?.storage_tier ?? "full"));
  let loading = $derived(docQuery.isProcessing);
  let loadError = $derived(docQuery.error ? failureText(docQuery.error) : "");
  let authError = $derived(
    docQuery.error?.reason === "error" && isUnauthorized(docQuery.error.error),
  );

  let tierError = $state("");
  let deleteError = $state("");

  const deleteTask = createTask({
    execute: (signal: AbortSignal) =>
      api(`/documents/${encodeURIComponent(id)}`, { method: "DELETE", signal }),
    onSuccess() {
      void goto(resolve("/"));
    },
    onFailure(failure) {
      deleteError = failureText(failure);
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
      tierError = "";
      docQuery.run(id);
    },
    onFailure(failure) {
      tierError = failureText(failure);
    },
  });

  /// Scrolls the first match into view once the body is on screen, and again when
  /// the body or the incoming query changes.
  function scrollToMatch(node: HTMLElement): void {
    const query = highlightQuery;
    if (!doc?.body || !query) return;
    const range = firstMatchRange(node, query);
    if (!range) return;
    const rect = range.getBoundingClientRect();
    const margin = window.innerHeight * 0.2;
    if (rect.top >= margin && rect.bottom <= window.innerHeight - margin) return;
    window.scrollTo({
      top: window.scrollY + rect.top - window.innerHeight / 2 + rect.height / 2,
      behavior: "smooth",
    });
  }

  let changingTier = $derived(tierTask.isProcessing);

  function moveTier(target: "archived" | "full"): void {
    tierError = "";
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
    deleteError = "";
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
          <Badge>{doc.source_type}</Badge>
          <Badge
            variant="custom"
            class={tier.badge}
            title={tier.description}
            aria-label={`Storage tier: ${tier.label}. ${tier.description}`}
          >
            {tier.label}
          </Badge>
          {#if doc.domain}
            <Badge>{doc.domain}</Badge>
          {/if}
          <Badge>{formatDateTime(doc.captured_at)}</Badge>
          <Badge>{doc.word_count} words</Badge>
          <Badge>{doc.embedded_count}/{doc.chunk_count} embedded</Badge>
          {#if !doc.embedded}
            <Badge variant="warn">not fully embedded</Badge>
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
      </div>
    </div>

    {#if tierError}
      <Alert variant="error" class="mt-3">{tierError}</Alert>
    {/if}

    <div class="mt-4 mb-4">
      <TagChips tags={doc.tags} />
    </div>

    {#if doc.summary}
      <p class="text-muted mb-4 text-sm leading-6">{doc.summary}</p>
    {/if}

    {#if doc.body}
      <div {@attach scrollToMatch}>
        <DocumentBody body={doc.body} url={doc.url} sourceType={doc.source_type} {highlightQuery} />
      </div>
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

    <div class="border-line mt-6 border-t pt-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 class="text-sm font-semibold">Danger zone</h2>
          <p class="text-muted mt-1 text-sm leading-6">
            Remove this memory and its chunks, embeddings and tags. This cannot be undone.
          </p>
        </div>
        <Button variant="danger" onclick={removeDocument} disabled={deleting || changingTier}>
          {deleting ? "Deleting…" : "Delete memory"}
        </Button>
      </div>
      {#if deleteError}
        <Alert variant="error" class="mt-3">{deleteError}</Alert>
      {/if}
    </div>
  </Panel>
{/if}
