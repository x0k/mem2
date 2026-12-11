<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Badge, Button, Panel, PanelHead } from "mem2-ui";
  import Globe from "~icons/lucide/globe";
  import Layers from "~icons/lucide/layers";
  import Shapes from "~icons/lucide/shapes";
  import Tags from "~icons/lucide/tags";

  import { api, failureText, isUnauthorized } from "#lib/api.ts";
  import { hitCard } from "#lib/cards.ts";
  import { categoryIcons } from "#lib/category-icons.ts";
  import DocumentBody from "#lib/components/DocumentBody.svelte";
  import MemoryCard from "#lib/components/MemoryCard.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { formatDateTime } from "#lib/format.ts";
  import { firstMatchRange } from "#lib/highlight.ts";
  import { ExternalLink } from "#lib/icons.ts";
  import { m } from "#lib/paraglide/messages.js";
  import { getLocale } from "#lib/paraglide/runtime.js";
  import { createQuery, createTask } from "#lib/task.svelte.ts";
  import { tierInfo } from "#lib/tiers.ts";
  import type { DocumentBody as DocumentDetail, RelatedResponse } from "#lib/types.ts";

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
  const relatedQuery = createQuery({
    execute: (signal: AbortSignal, documentId: string) =>
      api<RelatedResponse>(`/documents/${encodeURIComponent(documentId)}/related?limit=5`, {
        signal,
      }),
    deps: (): [string] => [id],
  });
  let related = $derived(relatedQuery.isSuccess ? (relatedQuery.current?.related ?? []) : []);
  let doc = $derived(docQuery.current ?? null);
  let tier = $derived(tierInfo(doc?.storage_tier ?? "full"));
  let loading = $derived(docQuery.isProcessing);
  let loadError = $derived(docQuery.error ? failureText(docQuery.error) : "");
  let authError = $derived(
    docQuery.error?.reason === "error" && isUnauthorized(docQuery.error.error),
  );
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
  async function removeDocument(): Promise<void> {
    if (!doc) return;
    const label = doc.title || doc.id;
    const confirmed = await askConfirm(m.document_delete_confirm_message({ label }), {
      title: m.document_delete_memory(),
      confirmLabel: m.document_delete_confirm_label(),
      danger: true,
    });
    if (!confirmed) return;
    deleteError = "";
    deleteTask.run();
  }
</script>

<div class="mb-4 text-sm">
  <a href={resolve("/")}>{m.document_back_to_search()}</a>
</div>
{#if loadError}
  <Alert variant="error">
    {loadError}
    {#if authError}
      · <a href={resolve("/account")}>{m.document_open_account()}</a>
    {/if}
  </Alert>
{:else if loading && !doc}
  <p class="text-muted text-sm">{m.list_loading()}</p>
{:else if doc}
  <Panel>
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <h1 class="text-lg font-semibold wrap-break-word">
          {doc.title || doc.url || doc.id}
        </h1>
        <div class="text-muted mt-2 flex flex-wrap items-center gap-1.5 text-xs">
          <Badge><Shapes class="size-3.5" aria-hidden="true" />{doc.source_type}</Badge>
          <Badge
            variant="custom"
            class={tier.badge}
            title={tier.description}
            aria-label={m.document_storage_tier_aria_label({
              label: tier.label,
              description: tier.description,
            })}
          >
            <Layers class="size-3.5" aria-hidden="true" />{tier.label}
          </Badge>
          {#if doc.domain}
            <Badge><Globe class="size-3.5" aria-hidden="true" />{doc.domain}</Badge>
          {/if}
          {#each doc.categories ?? [] as category (category.kind)}
            {const CategoryIcon = $derived(categoryIcons[category.kind] ?? Tags)}
            <Badge title={category.kind}
              ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
            >
          {/each}
          <span>{formatDateTime(doc.captured_at)}</span>
          <span>· {m.card_word_count({ count: doc.word_count })}</span>
          <span
            >· {m.document_embedded_ratio({
              embedded: doc.embedded_count.toLocaleString(getLocale()),
              total: doc.chunk_count.toLocaleString(getLocale()),
            })}</span
          >
          {#if !doc.embedded}
            <Badge variant="warn">{m.card_not_fully_embedded()}</Badge>
          {/if}
        </div>
      </div>
      {#if doc.url}
        {const originalUrl = $derived(doc.url)}
        <Button
          variant="secondary"
          size="sm"
          class="shrink-0"
          onclick={() => window.open(originalUrl, "_blank", "noopener")}
        >
          <ExternalLink aria-hidden="true" class="h-4 w-4" />
          {m.common_open_original()}
        </Button>
      {/if}
    </div>
    {#if doc.summary}
      <p class="border-accent/40 text-muted mt-5 border-l-2 pl-3 text-sm leading-6">
        {doc.summary}
      </p>
    {/if}
    {#if doc.body}
      <div {@attach scrollToMatch} class="mt-5">
        <DocumentBody body={doc.body} url={doc.url} sourceType={doc.source_type} {highlightQuery} />
      </div>
    {:else}
      <p class="text-muted mt-5 text-sm leading-6">
        {#if doc.storage_tier === "semantic"}
          {m.document_text_not_stored_semantic({ tier: tier.label })}
        {:else if doc.storage_tier === "stub" && doc.summary}
          {m.document_text_not_stored_stub_with_summary({ tier: tier.label })}
        {:else if doc.storage_tier === "stub"}
          {m.document_text_not_stored_stub_without_summary({ tier: tier.label })}
        {:else}
          {m.document_text_not_available({ tier: tier.label })}
        {/if}
        {tier.description}
      </p>
    {/if}
    <div class="border-line mt-6 border-t pt-4">
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 class="text-sm font-semibold">{m.common_danger_zone()}</h2>
          <p class="text-muted mt-1 text-sm leading-6">
            {m.document_danger_zone_description()}
          </p>
        </div>
        <Button variant="danger" onclick={removeDocument} disabled={deleting}>
          {deleting ? m.common_deleting() : m.document_delete_memory()}
        </Button>
      </div>
      {#if deleteError}
        <Alert variant="error" class="mt-3">{deleteError}</Alert>
      {/if}
    </div>
  </Panel>
  {#if relatedQuery.isSuccess && related.length > 0}
    <section aria-labelledby="related-title" class="mt-8">
      <PanelHead
        id="related-title"
        title={m.document_related_title()}
        description={m.document_related_description()}
      />
      <div class="mt-3 space-y-3">
        {#each related as hit (hit.document_id)}
          <MemoryCard item={hitCard(hit)} />
        {/each}
      </div>
    </section>
  {/if}
{/if}
