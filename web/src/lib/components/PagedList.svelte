<script lang="ts">
  import { resolve } from "$app/paths";
  import { Alert, Button, DocumentCard } from "mem2-ui";
  import { createQuery } from "mem2-ui/task.svelte.js";
  import { tick } from "svelte";

  import { m } from "#lib/paraglide/messages.js";

  import { failureText, isUnauthorized } from "../api";
  import {
    toDocumentCardData,
    webDocumentCardLabels,
    type CardPage,
    type MemoryCard as MemoryCardData,
  } from "../cards";
  import { formatDateTime } from "../format";
  import type { Category } from "../types";
  interface Props {
    /// Identity of the request behind the list: a change restarts it at page 0.
    requestKey: string;
    /// Loads one page starting at `offset` rows into the result.
    loadPage: (signal: AbortSignal, offset: number) => Promise<CardPage>;
    emptyText?: string;
    /// Terms to mark in titles and snippets, usually the current search query.
    highlightQuery?: string;
    /// Applies a category filter when a category chip is clicked.
    onCategoryClick: (category: Category) => void;
    /// Applies a domain filter when a domain chip is clicked.
    onDomainClick: (domain: string) => void;
    /// Categories currently active in the filters; a matching chip renders selected.
    selectedCategories: Category[];
    /// Domain currently in the Domain filter; a matching domain chip renders selected.
    selectedDomain: string;
  }
  let {
    requestKey,
    loadPage,
    emptyText = "",
    highlightQuery = "",
    onCategoryClick,
    onDomainClick,
    selectedCategories,
    selectedDomain,
  }: Props = $props();
  /// How close the sentinel gets to the viewport before the next page starts.
  const LOAD_MARGIN = 400;
  interface LoadedPage {
    offset: number;
    page: CardPage;
  }
  const emptyPage: LoadedPage = {
    offset: 0,
    page: { cards: [], count: 0, hasMore: true },
  };
  let items = $state<MemoryCardData[]>([]);
  let summary = $state("");
  let notes = $state<string[]>([]);
  let hasMore = $state(true);
  let sentinel: HTMLDivElement | null = null;
  /// Incremented to request the next page; the query's deps turn it into a run.
  let pageToken = $state(0);
  /// Plain state: `execute` and `onSuccess` read and advance the cursor without
  /// making the deps effect re-run on every page.
  let activeKey = "";
  let nextOffset = 0;
  const pageQuery = createQuery({
    execute: async (signal: AbortSignal, runKey: string, _token: number) => {
      // A new request key starts at zero; the same key continues from the cursor.
      const offset = runKey === activeKey ? nextOffset : 0;
      return { offset, page: await loadPage(signal, offset) };
    },
    initialValue: emptyPage,
    deps: (): [string, number] => [requestKey, pageToken],
    onSuccess: ({ offset, page }, runKey) => {
      let grew = page.cards.length;
      if (offset === 0) {
        items = page.cards;
      } else {
        // Rows can shift between pages, so skip anything already on screen.
        const seen = new Set(items.map((item) => item.key));
        const fresh = page.cards.filter((item) => !seen.has(item.key));
        grew = fresh.length;
        items = [...items, ...fresh];
      }
      activeKey = runKey;
      nextOffset = offset + page.count;
      hasMore = page.hasMore;
      summary = page.summary ?? "";
      notes = page.notes ?? [];
      // A page of only duplicates adds no height, so topping the viewport up
      // again would just walk offsets without moving the sentinel.
      if (grew > 0) void fillViewport();
    },
  });
  let pageError = $derived.by(() => {
    const failure = pageQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureText(failure);
  });
  let pageAuthError = $derived(
    pageQuery.error?.reason === "error" && isUnauthorized(pageQuery.error.error),
  );
  let showEmpty = $derived(
    items.length === 0 && !pageQuery.isFailed && !pageQuery.isProcessing && emptyText !== "",
  );
  function loadMore(): void {
    if (pageQuery.isProcessing) return;
    // A failed page keeps its cursor, so the same call retries it.
    if (!hasMore && !pageQuery.isFailed) return;
    pageToken += 1;
  }
  /// A short first page on a tall screen leaves the sentinel in view, where no
  /// new intersection is reported. Top the viewport up explicitly.
  async function fillViewport(): Promise<void> {
    await tick();
    if (!sentinel || !hasMore || pageQuery.isProcessing) return;
    if (sentinel.getBoundingClientRect().top <= window.innerHeight + LOAD_MARGIN) {
      loadMore();
    }
  }
  function observeSentinel(node: HTMLDivElement): () => void {
    sentinel = node;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadMore();
      },
      { rootMargin: `${LOAD_MARGIN}px 0px` },
    );
    observer.observe(node);
    return () => {
      observer.disconnect();
      sentinel = null;
    };
  }
</script>

{#if pageError}
  <Alert variant="error" class="mt-3">
    {pageError}
    {#if pageAuthError}
      · <a href={resolve("/account")}>{m.list_open_account()}</a>
    {/if}
  </Alert>
{/if}
{#if summary}
  <!-- Deliberately mirrors PanelHead's description spacing (mt-1, leading-6) so
       the Results and Discover columns align when shown side by side. -->
  <p class="text-muted mt-1 text-sm leading-6">{summary}</p>
{/if}
{#each notes as note, index (index)}
  <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
{/each}
{#if items.length === 0}
  {#if pageQuery.status === "idle" || pageQuery.isProcessing}
    <p class="text-muted mt-1 text-sm leading-6">{m.list_loading()}</p>
  {:else if showEmpty}
    <p class="text-muted mt-1 text-sm leading-6">{emptyText}</p>
  {/if}
{:else}
  <div class="mt-3 space-y-3">
    {#each items as item (item.key)}
      <DocumentCard
        {...toDocumentCardData(item)}
        labels={webDocumentCardLabels}
        formatDate={formatDateTime}
        {highlightQuery}
        {onCategoryClick}
        {onDomainClick}
        {selectedCategories}
        {selectedDomain}
      />
    {/each}
  </div>
{/if}
<div {@attach observeSentinel} class="mt-4 flex justify-center">
  {#if pageQuery.isProcessing && items.length > 0}
    <span class="text-muted text-sm" aria-live="polite">{m.list_loading()}</span>
  {:else if pageQuery.isFailed}
    <Button onclick={loadMore}>{m.list_retry()}</Button>
  {:else if hasMore && items.length > 0}
    <Button onclick={loadMore}>{m.list_load_more()}</Button>
  {:else if items.length > 0}
    <span class="text-muted text-sm">{m.list_no_more_results()}</span>
  {/if}
</div>
