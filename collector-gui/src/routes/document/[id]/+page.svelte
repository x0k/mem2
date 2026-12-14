<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Badge, Button, DocumentCard, Panel, PanelHead, Spinner } from "mem2-ui";
  import { categoryIcon } from "mem2-ui/category-icons.js";
  import { formatDateTime } from "mem2-ui/format.js";
  import { localeManager } from "mem2-ui/locale.svelte.js";
  import { sourceIcon } from "mem2-ui/source-icons.js";
  import { createQuery, createTask } from "mem2-ui/task.svelte.js";
  import ArrowLeft from "~icons/lucide/arrow-left";
  import ExternalLink from "~icons/lucide/external-link";
  import Globe from "~icons/lucide/globe";
  import Layers from "~icons/lucide/layers";

  import {
    buildDocumentCardLabels,
    categoryKindLabel,
    hasLocalCollectedSource,
    hitToCard,
    sourceTypeLabel,
  } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { failureMessage, getApp } from "#lib/store.svelte";
  import {
    clientDeleteDocument,
    clientGetDocument,
    clientGetRelated,
    type DocumentBody,
    type Hit,
  } from "#lib/tauri";

  const app = getApp();
  const id = $derived(page.params.id ?? "");

  // Storage-tier labels/descriptions mirror web's tiers.ts + en.json
  // (all tiers share the same muted badge styling).
  const TIER_INFO = $derived.by<Record<string, { label: string; description: string }>>(() => ({
    full: {
      label: m.doc_tier_full_label(),
      description: m.doc_tier_full_description(),
    },
    semantic: {
      label: m.doc_tier_semantic_label(),
      description: m.doc_tier_semantic_description(),
    },
    stub: {
      label: m.doc_tier_stub_label(),
      description: m.doc_tier_stub_description(),
    },
  }));

  interface DocResult {
    documentId: string;
    document: DocumentBody;
  }
  interface RelatedResult {
    documentId: string;
    related: Hit[];
  }

  // Results are wrapped with the id they were fetched for and only shown
  // when that id is still current, so navigating between documents never
  // flashes the previous one. Both queries gate on connectionReady in deps.
  const docQuery = createQuery({
    timeoutMs: 120_000,
    execute: async (
      _signal: AbortSignal,
      documentId: string,
      ready: boolean,
    ): Promise<DocResult | null> => {
      if (!ready || !documentId) return null;
      return { documentId, document: await clientGetDocument(documentId) };
    },
    initialValue: null as DocResult | null,
    deps: (): [string, boolean] => [id, app.connectionReady],
  });

  const relatedQuery = createQuery({
    timeoutMs: 120_000,
    execute: async (
      _signal: AbortSignal,
      documentId: string,
      ready: boolean,
    ): Promise<RelatedResult | null> => {
      if (!ready || !documentId) return null;
      const out = await clientGetRelated(documentId, 5);
      return { documentId, related: out.related ?? [] };
    },
    initialValue: null as RelatedResult | null,
    deps: (): [string, boolean] => [id, app.connectionReady],
  });

  const doc = $derived.by(() => {
    const current = docQuery.current;
    return current && current.documentId === id ? current.document : null;
  });
  const tier = $derived(TIER_INFO[doc?.storage_tier ?? "full"] ?? TIER_INFO.full);
  const related = $derived.by(() => {
    const current = relatedQuery.current;
    return current && current.documentId === id ? current.related : [];
  });
  const loadError = $derived.by(() => {
    if (!app.connectionReady) return "";
    const failure = docQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureMessage(failure);
  });
  const loading = $derived(!doc && !loadError && (docQuery.isProcessing || !app.connectionReady));

  // Two-step inline delete; the pending id ties the armed state (and any
  // error) to the document it was started for, so it cannot leak across
  // navigation to another document.
  let pendingDeleteId = $state<string | null>(null);
  let deleteError = $state<{ documentId: string; message: string } | null>(null);
  const confirmingDelete = $derived(pendingDeleteId !== null && pendingDeleteId === id);
  const shownDeleteError = $derived(
    deleteError && deleteError.documentId === id ? deleteError.message : "",
  );

  const deleteTask = createTask({
    timeoutMs: 120_000,
    execute: (_signal: AbortSignal, documentId: string) => clientDeleteDocument(documentId),
    onSuccess: () => {
      pendingDeleteId = null;
      deleteError = null;
      void goto(resolve("/"));
    },
    onFailure: (failure, documentId) => {
      deleteError = { documentId, message: failureMessage(failure) };
      pendingDeleteId = null;
    },
  });
  const deleting = $derived(deleteTask.isProcessing);

  function startDelete(): void {
    if (!doc) return;
    deleteError = null;
    pendingDeleteId = doc.id;
  }
  function cancelDelete(): void {
    pendingDeleteId = null;
    deleteError = null;
  }
  function confirmDelete(): void {
    if (!doc || deleting) return;
    deleteTask.run(doc.id);
  }
</script>

<div class="mb-4 text-sm">
  <a href={resolve("/")} class="inline-flex items-center gap-1.5"
    ><ArrowLeft class="size-4 shrink-0" aria-hidden="true" />{m.doc_back_to_all_memories()}</a
  >
</div>

{#if loadError}
  <Alert variant="error">{loadError}</Alert>
{:else if loading}
  <Panel>
    <p class="text-muted flex items-center gap-2 text-sm"><Spinner /> {m.doc_loading()}</p>
  </Panel>
{:else if doc}
  {@const DocSourceIcon = sourceIcon(doc.source_type)}
  <Panel>
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h1 class="text-lg font-semibold break-words">
          {doc.title || doc.url || m.doc_untitled()}
        </h1>
        <div class="text-muted mt-2 flex flex-wrap items-center gap-1.5 text-xs">
          <Badge
            ><DocSourceIcon class="size-3.5" aria-hidden="true" />{sourceTypeLabel(
              doc.source_type,
            )}</Badge
          >
          <Badge
            variant="custom"
            class="border-line text-muted"
            title={tier.description}
            aria-label={m.doc_storage_tier_aria_label({
              label: tier.label,
              description: tier.description,
            })}
          >
            <Layers class="size-3.5" aria-hidden="true" />{tier.label}
          </Badge>
          {#if doc.domain}
            <Badge><Globe class="size-3.5" aria-hidden="true" />{doc.domain}</Badge>
          {/if}
          {#each doc.categories ?? [] as category (`${category.kind}:${category.label}`)}
            {const CategoryIcon = $derived(categoryIcon(category.kind))}
            <Badge title={categoryKindLabel(category.kind)}
              ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
            >
          {/each}
          <span>{formatDateTime(doc.captured_at)}</span>
          <span>· {m.doc_word_count({ count: doc.word_count })}</span>
          <span
            >· {m.doc_embedded_ratio({
              embedded: doc.embedded_count.toLocaleString(localeManager.locale),
              total: doc.chunk_count.toLocaleString(localeManager.locale),
            })}</span
          >
          {#if !doc.embedded}
            <Badge variant="warn">{m.doc_not_fully_embedded()}</Badge>
          {/if}
        </div>
      </div>
      {#if doc.url}
        <a
          href={doc.url}
          rel="external noopener noreferrer"
          target="_blank"
          class="focus-visible:outline-accent border-line bg-panel-2 text-ink hover:border-accent inline-flex shrink-0 cursor-pointer items-center justify-center gap-1.5 rounded-md border px-2 py-1 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2"
          ><ExternalLink class="h-4 w-4" aria-hidden="true" />{m.doc_open_original()}</a
        >
      {/if}
    </div>

    {#if doc.summary}
      <p class="border-accent/40 text-muted mt-5 border-l-2 pl-3 text-sm leading-6">
        {doc.summary}
      </p>
    {/if}

    {#if doc.body}
      <p class="mt-5 text-sm leading-7 break-words whitespace-pre-wrap">{doc.body}</p>
    {:else}
      <p class="text-muted mt-5 text-sm leading-6">
        {m.doc_text_not_stored()}{doc.summary ? m.doc_text_not_stored_summary_suffix() : ""}
      </p>
    {/if}

    <div class="border-line mt-6 border-t pt-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 class="text-sm font-semibold">{m.doc_danger_zone()}</h2>
          <p class="text-muted mt-1 text-sm">
            {m.doc_danger_zone_description()}
          </p>
        </div>
        {#if confirmingDelete}
          <div class="flex flex-wrap items-center gap-2">
            <Button variant="danger" disabled={deleting} onclick={confirmDelete}>
              {deleting ? m.doc_deleting() : m.doc_confirm_delete()}
            </Button>
            <Button variant="ghost" disabled={deleting} onclick={cancelDelete}
              >{m.doc_keep()}</Button
            >
          </div>
        {:else}
          <Button variant="danger" disabled={deleting} onclick={startDelete}
            >{m.doc_delete_memory()}</Button
          >
        {/if}
      </div>
      {#if shownDeleteError}
        <Alert variant="error" class="mt-3">{shownDeleteError}</Alert>
      {/if}
    </div>
  </Panel>

  {#if relatedQuery.error && relatedQuery.error.reason !== "aborted"}
    <Alert variant="error" class="mt-3">
      {m.doc_related_load_failed({ message: failureMessage(relatedQuery.error) })}
      <Button
        variant="secondary"
        size="sm"
        class="ml-2"
        onclick={() => relatedQuery.run(id, app.connectionReady)}>{m.doc_retry()}</Button
      >
    </Alert>
  {:else if related.length > 0}
    <section aria-labelledby="related-title" class="mt-8">
      <PanelHead
        id="related-title"
        title={m.doc_related_title()}
        description={m.doc_related_description()}
      />
      <div class="mt-3 space-y-3">
        {#each related as hit (hit.document_id)}
          {@const card = hitToCard(hit)}
          <DocumentCard
            {...card}
            labels={buildDocumentCardLabels()}
            onOpenFile={hasLocalCollectedSource(card.externalId, app.config?.sources ?? [])
              ? (id) => app.openCollectedFile(id)
              : undefined}
          />
        {/each}
      </div>
    </section>
  {/if}
{/if}
