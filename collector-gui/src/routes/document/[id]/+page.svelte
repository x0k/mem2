<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import {
    Alert,
    Badge,
    Button,
    createQuery,
    createTask,
    Panel,
    PanelHead,
    Spinner,
    type FailedTask,
    type UiIcon,
  } from "mem2-ui";
  import ArrowLeft from "~icons/lucide/arrow-left";
  import ExternalLink from "~icons/lucide/external-link";
  import Globe from "~icons/lucide/globe";
  import Hourglass from "~icons/lucide/hourglass";
  import Languages from "~icons/lucide/languages";
  import Layers from "~icons/lucide/layers";
  import Shapes from "~icons/lucide/shapes";
  import Tags from "~icons/lucide/tags";

  import DocumentCard, { type DocumentCardData } from "../../../lib/DocumentCard.svelte";
  import { getApp } from "../../../lib/store.svelte";
  import {
    clientDeleteDocument,
    clientGetDocument,
    clientGetRelated,
    type DocumentBody,
    type Hit,
  } from "../../../lib/tauri";

  const app = getApp();
  const id = $derived(page.params.id ?? "");

  function errorMessage(err: unknown): string {
    return err instanceof Error ? err.message : String(err);
  }
  function failureMessage(failure: FailedTask<unknown>): string {
    if (failure.reason === "error") return errorMessage(failure.error);
    if (failure.reason === "timeout") return "The operation timed out — try again.";
    return "The operation was aborted.";
  }
  function formatDateTime(value: string | null | undefined): string {
    if (!value) return "—";
    const date = new Date(value);
    return Number.isNaN(date.getTime())
      ? value
      : new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" }).format(
          date,
        );
  }

  // Storage-tier labels/descriptions mirror web's tiers.ts + en.json
  // (all tiers share the same muted badge styling).
  const TIER_INFO: Record<string, { label: string; description: string }> = {
    full: {
      label: "Full",
      description: "Original text, word index and vectors. Search finds it both ways.",
    },
    semantic: {
      label: "Semantic only",
      description: "Text is gone; vectors still answer meaning-based searches. Irreversible.",
    },
    stub: {
      label: "Stub",
      description: "Only the row and hashes remain. Nothing about the content is searchable.",
    },
  };

  // Per-category-kind glyphs, mirroring web's category-icons.ts.
  const CATEGORY_ICONS: Record<string, UiIcon> = {
    topic: Tags,
    durability: Hourglass,
    language: Languages,
  };
  function hitToCard(hit: Hit): DocumentCardData {
    return {
      id: hit.document_id,
      title: hit.title,
      snippet: hit.snippet,
      summary: hit.summary,
      sourceType: hit.source_type,
      domain: hit.domain,
      url: hit.url,
      capturedAt: hit.captured_at,
      categories: hit.categories ?? [],
      matched: hit.matched,
      score: hit.score,
      distance: hit.distance,
    };
  }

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
    ><ArrowLeft class="size-4 shrink-0" aria-hidden="true" />All memories</a
  >
</div>

{#if loadError}
  <Alert variant="error">{loadError}</Alert>
{:else if loading}
  <Panel>
    <p class="text-muted flex items-center gap-2 text-sm"><Spinner /> Loading…</p>
  </Panel>
{:else if doc}
  <Panel>
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h1 class="text-lg font-semibold break-words">
          {doc.title || doc.url || "Untitled"}
        </h1>
        <div class="text-muted mt-2 flex flex-wrap items-center gap-1.5 text-xs">
          <Badge><Shapes class="size-3.5" aria-hidden="true" />{doc.source_type}</Badge>
          <Badge
            variant="custom"
            class="border-line text-muted"
            title={tier.description}
            aria-label={`Storage tier: ${tier.label}. ${tier.description}`}
          >
            <Layers class="size-3.5" aria-hidden="true" />{tier.label}
          </Badge>
          {#if doc.domain}
            <Badge><Globe class="size-3.5" aria-hidden="true" />{doc.domain}</Badge>
          {/if}
          {#each doc.categories ?? [] as category (`${category.kind}:${category.label}`)}
            {const CategoryIcon = $derived(CATEGORY_ICONS[category.kind] ?? Tags)}
            <Badge title={category.kind}
              ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
            >
          {/each}
          <span>{formatDateTime(doc.captured_at)}</span>
          <span>· {doc.word_count} {doc.word_count === 1 ? "word" : "words"}</span>
          <span
            >· {doc.embedded_count.toLocaleString()}/{doc.chunk_count.toLocaleString()} embedded</span
          >
          {#if !doc.embedded}
            <Badge variant="warn">not fully embedded</Badge>
          {/if}
        </div>
      </div>
      {#if doc.url}
        <a
          href={doc.url}
          rel="external noopener noreferrer"
          target="_blank"
          class="focus-visible:outline-accent border-line bg-panel-2 text-ink hover:border-accent inline-flex shrink-0 cursor-pointer items-center justify-center gap-1.5 rounded-md border px-2 py-1 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2"
          ><ExternalLink class="h-4 w-4" aria-hidden="true" />Open original</a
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
        The full text is no longer stored at this tier.{doc.summary
          ? " The summary above is all that remains."
          : ""}
      </p>
    {/if}

    <div class="border-line mt-6 border-t pt-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 class="text-sm font-semibold">Danger zone</h2>
          <p class="text-muted mt-1 text-sm">
            This permanently deletes this memory from your server.
          </p>
        </div>
        {#if confirmingDelete}
          <div class="flex flex-wrap items-center gap-2">
            <Button variant="danger" disabled={deleting} onclick={confirmDelete}>
              {deleting ? "Deleting…" : "Confirm delete"}
            </Button>
            <Button variant="ghost" disabled={deleting} onclick={cancelDelete}>Keep</Button>
          </div>
        {:else}
          <Button variant="danger" disabled={deleting} onclick={startDelete}>Delete memory</Button>
        {/if}
      </div>
      {#if shownDeleteError}
        <Alert variant="error" class="mt-3">{shownDeleteError}</Alert>
      {/if}
    </div>
  </Panel>

  {#if related.length > 0}
    <section aria-labelledby="related-title" class="mt-8">
      <PanelHead
        id="related-title"
        title="Related memories"
        description="Closest to this one by meaning, from stored embeddings."
      />
      <div class="mt-3 space-y-3">
        {#each related as hit (hit.document_id)}
          <DocumentCard {...hitToCard(hit)} />
        {/each}
      </div>
    </section>
  {/if}
{/if}
