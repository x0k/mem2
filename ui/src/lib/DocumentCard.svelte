<script lang="ts" module>
  import type { CategoryKind } from "./types";

  /** One assigned-category label on a document row. */
  export interface DocumentCardCategory {
    kind: CategoryKind;
    label: string;
  }

  /**
   * Unified view-model for a document row, whether from a document list
   * summary or a search/related hit. Field names are camelCase; host
   * mappers build one of these per row and spread it as props. `snippet`
   * is display-ready (cleaned, with summary fallback applied by the
   * mapper); `sourceLabel`/`fallbackTitle` are host-computed strings.
   */
  export interface DocumentCardData {
    id: string;
    title: string | null;
    snippet: string | null;
    sourceType: string;
    sourceLabel?: string;
    domain: string | null;
    url: string | null;
    capturedAt: string;
    categories: DocumentCardCategory[];
    matched?: string | null;
    distance?: number | null;
    chunkOrdinal?: number | null;
    wordCount?: number;
    embedded?: boolean;
    externalId?: string | null;
    fallbackTitle?: string;
  }

  /**
   * Host-supplied copy for everything the card renders itself, so each
   * app keeps its own i18n source (web: Paraglide messages, collector
   * GUI: English literals pending its catalog).
   */
  export interface DocumentCardLabels {
    matchedBoth: string;
    matchedText: string;
    matchedSemantic: string;
    percentSimilar: (percent: number) => string;
    vectorDistanceTitle: (distance: number) => string;
    cosineDistanceTitle: (distance: number) => string;
    filterByCategory: (kind: string, label: string) => string;
    filterByDomain: (domain: string) => string;
    notFullyEmbedded: string;
    openOriginal: string;
    /** Tooltip/aria for the local-file button; falls back to "Open file". */
    openFile?: string;
    chunk: (number: number) => string;
    wordCount: (count: number) => string;
  }
</script>

<script lang="ts">
  import ExternalLink from "~icons/lucide/external-link";
  import FolderOpen from "~icons/lucide/folder-open";
  import Globe from "~icons/lucide/globe";

  import Badge from "./Badge.svelte";
  import { categoryIcon } from "./category-icons";
  import Checkbox from "./Checkbox.svelte";
  import { formatDateTime } from "./format";
  import Highlight from "./Highlight.svelte";
  import { sourceIcon } from "./source-icons";

  interface Props extends DocumentCardData {
    /** Host copy for the card's own chrome (see DocumentCardLabels). */
    labels: DocumentCardLabels;
    /** Terms to mark in the title and snippet (search results). */
    highlightQuery?: string;
    /** When provided, category chips act as filters; otherwise plain badges. */
    onCategoryClick?: (category: DocumentCardCategory) => void;
    /** When provided, the domain chip acts as a filter; otherwise a plain badge. */
    onDomainClick?: (domain: string) => void;
    /** Categories currently active as filters; a matching chip renders selected. */
    selectedCategories?: DocumentCardCategory[];
    /** Domain currently in the Domain filter; a matching domain chip renders selected. */
    selectedDomain?: string;
    /** When provided (and the card has an `externalId`), renders a
     * local-file button reporting it — for hosts that can resolve
     * collected files on this machine (e.g. the collector GUI). Hosts
     * gate per card by passing it only for documents that have a local
     * file, so no separate visibility flag is needed. */
    onOpenFile?: (externalId: string) => void;
    /** Date formatter; defaults to the shared ambient-locale one (hosts with
     * an explicit locale cache, e.g. web's Paraglide one, pass their own). */
    formatDate?: (value: string | null | undefined) => string;
    /** Selection mode is active (the host derives this from "at least one
     * document is selected"): the leading chip becomes a checkbox. While
     * inactive no checkbox is shown, but card clicks still toggle — that
     * is how the first document gets selected. */
    selectionMode?: boolean;
    /** Selection is available (mass actions): when provided, clicking the
     * card toggles its selection (reported with the card id) and only the
     * title link navigates (no stretched link). Without it the card
     * keeps its stretched-link navigation. */
    onToggleSelect?: (id: string, selected: boolean) => void;
    /** Current selection state (used with `onToggleSelect`). */
    selected?: boolean;
    /** Aria label for the selection checkbox. */
    selectLabel?: string;
  }
  let {
    id,
    title,
    snippet,
    sourceType,
    sourceLabel,
    domain,
    url,
    capturedAt,
    categories = [],
    matched,
    distance,
    chunkOrdinal,
    wordCount,
    embedded,
    externalId,
    fallbackTitle,
    labels,
    highlightQuery = "",
    onCategoryClick,
    onDomainClick,
    selectedCategories = [],
    selectedDomain = "",
    onOpenFile,
    formatDate = formatDateTime,
    selectionMode = false,
    onToggleSelect,
    selected = false,
    selectLabel,
  }: Props = $props();

  const displayTitle = $derived(title || url || fallbackTitle || id);
  const href = $derived(
    highlightQuery
      ? `/document/${encodeURIComponent(id)}?highlight=${encodeURIComponent(highlightQuery)}`
      : `/document/${encodeURIComponent(id)}`,
  );
  /// Per-source glyph shown in the card's leading chip.
  const SourceIcon = $derived(sourceIcon(sourceType));
  const chipLabel = $derived(sourceLabel ?? sourceType);
  const domainText = $derived(domain ?? "");
  const domainSelected = $derived(selectedDomain !== "" && selectedDomain === domainText);
  const matchedLabel = $derived(
    matched === "both"
      ? labels.matchedBoth
      : matched === "text"
        ? labels.matchedText
        : matched === "semantic"
          ? labels.matchedSemantic
          : (matched ?? null),
  );

  // When selection is available, a click anywhere on the card (except
  // links and buttons — title, chips, open-file, external) toggles
  // selection; only the title link navigates. This is active even before
  // anything is selected (no selection mode yet), since that first click
  // is what activates it.
  function onCardClick(event: MouseEvent): void {
    if (!onToggleSelect) return;
    if ((event.target as HTMLElement).closest("a, button")) return;
    onToggleSelect(id, !selected);
  }
</script>

<article
  class={[
    "border-line bg-panel-2/50 focus-within:border-accent/60 focus-within:outline-accent relative flex gap-3 rounded-lg border p-3 focus-within:outline-2 focus-within:outline-offset-2",
    selectionMode && selected && "border-accent bg-accent-soft/40",
    onToggleSelect && "cursor-pointer",
  ]}
  onclick={onCardClick}
>
  {#if selectionMode && onToggleSelect}
    <span
      class="border-line bg-panel relative z-10 mt-0.5 grid size-9 shrink-0 place-items-center rounded-md border"
    >
      <Checkbox
        checked={selected}
        onchange={(value) => onToggleSelect(id, value)}
        ariaLabel={selectLabel ?? displayTitle}
        title={selectLabel ?? displayTitle}
      />
    </span>
  {:else}
    <span
      role="img"
      aria-label={chipLabel}
      title={chipLabel}
      class="text-muted border-line bg-panel mt-0.5 grid size-9 shrink-0 place-items-center rounded-md border"
    >
      <SourceIcon class="size-4" />
    </span>
  {/if}
  <div class="min-w-0 flex-1">
    <h3 class="text-base leading-snug font-semibold">
      <!-- The query rides along so the detail page can mark and scroll to it.
           The stretched ::after link makes the whole card clickable. -->
      <a
        {href}
        class={[
          "text-ink focus-visible:outline-none",
          !onToggleSelect && "after:absolute after:inset-0 after:rounded-lg",
        ]}
      >
        {#if highlightQuery}
          <Highlight text={displayTitle} query={highlightQuery} />
        {:else}
          {displayTitle}
        {/if}
      </a>
    </h3>
    {#if snippet}
      <p class="text-ink/85 mt-1.5 line-clamp-3 text-sm leading-6 break-words">
        {#if highlightQuery}
          <Highlight text={snippet} query={highlightQuery} />
        {:else}
          {snippet}
        {/if}
      </p>
    {/if}
    <div
      class="border-line/60 relative z-10 mt-3 flex flex-wrap items-center gap-1.5 border-t pt-2.5 text-xs"
    >
      {#if highlightQuery}
        {#if matched}
          <Badge
            variant="accent"
            title={typeof distance === "number" ? labels.vectorDistanceTitle(distance) : undefined}
            >{matchedLabel}{typeof distance === "number"
              ? ` · ${Math.round((1 - distance) * 100)}%`
              : ""}</Badge
          >
        {/if}
      {:else if typeof distance === "number"}
        <Badge variant="accent" title={labels.cosineDistanceTitle(distance)}
          >{labels.percentSimilar(Math.round((1 - distance) * 100))}</Badge
        >
      {/if}
      {#if domain}
        {#if onDomainClick}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={labels.filterByDomain(domainText)}
            onclick={() => onDomainClick?.(domainText)}
          >
            <Badge
              class={domainSelected
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent transition-colors"}
              ><Globe class="size-3.5" aria-hidden="true" />{domain}</Badge
            >
          </button>
        {:else}
          <Badge><Globe class="size-3.5" aria-hidden="true" />{domain}</Badge>
        {/if}
      {/if}
      {#each categories as category (category.kind)}
        {const CategoryIcon = $derived(categoryIcon(category.kind))}
        {const categorySelected = $derived(
          selectedCategories.some(
            (entry) => entry.kind === category.kind && entry.label === category.label,
          ),
        )}
        {#if onCategoryClick}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={labels.filterByCategory(category.kind, category.label)}
            aria-pressed={categorySelected}
            onclick={() => onCategoryClick?.(category)}
          >
            <Badge
              title={category.kind}
              class={categorySelected
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent transition-colors"}
              ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
            >
          </button>
        {:else}
          <Badge title={category.kind}
            ><CategoryIcon class="size-3.5" aria-hidden="true" />{category.label}</Badge
          >
        {/if}
      {/each}
      {#if embedded === false}
        <Badge variant="warn">{labels.notFullyEmbedded}</Badge>
      {/if}
      <span class="text-muted ml-auto flex flex-wrap items-center gap-1.5">
        <span>{formatDate(capturedAt)}</span>
        {#if chunkOrdinal !== null && chunkOrdinal !== undefined && chunkOrdinal > 0}
          <span>· {labels.chunk(chunkOrdinal + 1)}</span>
        {/if}
        {#if wordCount !== undefined}
          <span>· {labels.wordCount(wordCount)}</span>
        {/if}
      </span>
    </div>
  </div>
  {#if onOpenFile && externalId}
    {@const openId = externalId}
    <button
      type="button"
      class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 cursor-pointer self-start rounded-md p-1.5 transition-colors"
      title={labels.openFile ?? "Open file"}
      aria-label={labels.openFile ?? "Open file"}
      onclick={() => onOpenFile?.(openId)}
    >
      <FolderOpen class="size-4" aria-hidden="true" />
    </button>
  {/if}
  {#if url}
    <a
      href={url}
      rel="external noreferrer noopener"
      target="_blank"
      title={labels.openOriginal}
      aria-label={labels.openOriginal}
      class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
    >
      <ExternalLink aria-hidden="true" class="size-4" />
    </a>
  {/if}
</article>
