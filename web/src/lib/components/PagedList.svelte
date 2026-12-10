<script lang="ts">
  import { resolve } from "$app/paths";
  import { Alert, Badge, Button } from "mem2-ui";
  import { tick } from "svelte";
  import Clapperboard from "~icons/lucide/clapperboard";
  import FileText from "~icons/lucide/file-text";
  import Globe from "~icons/lucide/globe";
  import Layers from "~icons/lucide/layers";
  import StickyNote from "~icons/lucide/sticky-note";
  import Tags from "~icons/lucide/tags";

  import { failureText, isUnauthorized } from "../api";
  import type { CardPage, MemoryCard } from "../cards";
  import { categoryIcons } from "../category-icons";
  import { formatDateTime } from "../format";
  import { ExternalLink } from "../icons";
  import { createQuery } from "../task.svelte";
  import type { Category } from "../types";
  import Highlight from "./Highlight.svelte";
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
  /// Per-source glyph shown in the card's leading chip.
  const sourceIcons: Record<string, typeof FileText> = {
    note: StickyNote,
    web: Globe,
    video: Clapperboard,
    document: FileText,
    other: Layers,
  };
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
  let items = $state<MemoryCard[]>([]);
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

{#snippet memoryCard(item: MemoryCard)}
  {const SourceIcon = $derived(sourceIcons[item.source_type] ?? FileText)}
  <article class="card-sm focus-within:border-accent/60 relative flex gap-3">
    <span
      role="img"
      aria-label={item.source_type}
      title={item.source_type}
      class="text-muted border-line bg-panel mt-0.5 grid size-9 shrink-0 place-items-center rounded-md border"
    >
      <SourceIcon class="size-4" />
    </span>
    <div class="min-w-0 flex-1">
      <h3 class="text-base leading-snug font-semibold">
        <!-- The query rides along so the detail page can mark and scroll to it.
             The stretched ::after link makes the whole card clickable. -->
        <a
          href={highlightQuery
            ? resolve(`/document/[id]?highlight=${encodeURIComponent(highlightQuery)}`, {
                id: item.document_id,
              })
            : resolve("/document/[id]", { id: item.document_id })}
          class="text-ink after:absolute after:inset-0 after:rounded-lg focus-visible:outline-none"
        >
          <Highlight text={item.title || item.url || item.document_id} query={highlightQuery} />
        </a>
      </h3>
      {#if item.snippet}
        <p
          class="text-ink/85 mt-1.5 line-clamp-3 text-sm leading-6 break-words whitespace-pre-wrap"
        >
          <Highlight text={item.snippet} query={highlightQuery} />
        </p>
      {/if}
      <div
        class="border-line/60 relative z-10 mt-3 flex flex-wrap items-center gap-1.5 border-t pt-2.5 text-xs"
      >
        {#if item.matched}
          <Badge
            variant="accent"
            title={item.distance !== null && item.distance !== undefined
              ? `Vector distance ${item.distance.toFixed(3)}`
              : undefined}>{item.matched}</Badge
          >
        {/if}
        {#if item.domain}
          {const domain = $derived(item.domain ?? "")}
          {const domainSelected = $derived(selectedDomain !== "" && selectedDomain === domain)}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={`Filter by domain ${domain}`}
            onclick={() => onDomainClick(domain)}
          >
            <Badge
              class={domainSelected
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent transition-colors"}
              ><Globe class="size-3.5" aria-hidden="true" />{item.domain}</Badge
            >
          </button>
        {/if}
        {#each item.categories ?? [] as category (category.kind)}
          {const CategoryIcon = $derived(categoryIcons[category.kind] ?? Tags)}
          {const categorySelected = $derived(
            selectedCategories.some(
              (entry) => entry.kind === category.kind && entry.label === category.label,
            ),
          )}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={`Filter by ${category.kind}: ${category.label}`}
            onclick={() => onCategoryClick(category)}
          >
            <Badge
              title={category.kind}
              class={categorySelected
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent transition-colors"}
              ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
            >
          </button>
        {/each}
        {#if item.embedded === false}
          <Badge variant="warn">not fully embedded</Badge>
        {/if}
        <span class="text-muted ml-auto flex flex-wrap items-center gap-1.5">
          <span>{formatDateTime(item.captured_at)}</span>
          {#if item.chunk_ordinal !== null && item.chunk_ordinal !== undefined}
            <span>· chunk {item.chunk_ordinal}</span>
          {/if}
          {#if item.word_count !== undefined}
            <span>· {item.word_count} words</span>
          {/if}
        </span>
      </div>
    </div>
    {#if item.url}
      <a
        href={item.url}
        rel="external noreferrer noopener"
        target="_blank"
        title="Open original"
        aria-label="Open original"
        class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
      >
        <ExternalLink aria-hidden="true" class="h-4 w-4" />
      </a>
    {/if}
  </article>
{/snippet}
{#if pageError}
  <Alert variant="error" class="mt-3">
    {pageError}
    {#if pageAuthError}
      · <a href={resolve("/account")}>Open Account</a>
    {/if}
  </Alert>
{/if}
{#if summary}
  <p class="text-muted mt-4 text-sm">{summary}</p>
{/if}
{#each notes as note, index (index)}
  <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
{/each}
{#if items.length === 0}
  {#if pageQuery.status === "idle" || pageQuery.isProcessing}
    <p class="text-muted mt-4 text-sm">loading…</p>
  {:else if showEmpty}
    <p class="text-muted mt-4 text-sm">{emptyText}</p>
  {/if}
{:else}
  <div class="mt-3 space-y-3">
    {#each items as item (item.key)}
      {@render memoryCard(item)}
    {/each}
  </div>
{/if}
<div {@attach observeSentinel} class="mt-4 flex justify-center">
  {#if pageQuery.isProcessing && items.length > 0}
    <span class="text-muted text-sm" aria-live="polite">Loading…</span>
  {:else if pageQuery.isFailed}
    <Button onclick={loadMore}>Retry</Button>
  {:else if hasMore && items.length > 0}
    <Button onclick={loadMore}>Load more</Button>
  {:else if items.length > 0}
    <span class="text-muted text-sm">No more results.</span>
  {/if}
</div>
