<script lang="ts" module>
  import type { Category as GenCategory } from "#lib/api-types/types.gen";
  import type { Category, CategoryKind, Hit } from "#lib/tauri";

  /** Narrow generated categories (kind: string) to the closed
   * CategoryKind union at the card boundary; the server only assigns
   * topic/durability/language (collector categorize KINDS). */
  export function toCardCategory(categories: GenCategory[] | undefined): Category[] {
    return (categories ?? []).map((c) => ({ ...c, kind: c.kind as CategoryKind }));
  }

  /** Unified view-model for a document row, whether from a document list
   * summary or a search/related hit. Field names are camelCase; parents
   * build one of these per row and spread it as props. */
  /** Build a card view-model from a search/related hit. */
  export function hitToCard(hit: Hit): DocumentCardData {
    return {
      id: hit.document_id,
      title: hit.title ?? null,
      snippet: hit.snippet,
      summary: hit.summary ?? null,
      sourceType: hit.source_type,
      domain: hit.domain ?? null,
      url: hit.url ?? null,
      capturedAt: hit.captured_at,
      categories: toCardCategory(hit.categories),
      matched: hit.matched,
      score: hit.score,
      distance: hit.distance,
    };
  }

  /** Shared capture-date formatting (ambient locale) for cards + detail. */
  export function formatDateTime(value: string | null | undefined): string {
    if (!value) return "—";
    const date = new Date(value);
    return Number.isNaN(date.getTime())
      ? value
      : new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" }).format(
          date,
        );
  }

  export interface DocumentCardData {
    id: string;
    title: string | null;
    snippet: string | null;
    summary: string | null;
    sourceType: string;
    domain: string | null;
    url: string | null;
    capturedAt: string;
    categories: Category[];
    matched?: Hit["matched"];
    score?: number;
    distance?: number | null;
  }
</script>

<script lang="ts">
  import { resolve } from "$app/paths";
  import { Badge } from "mem2-ui";
  import ExternalLink from "~icons/lucide/external-link";
  import Globe from "~icons/lucide/globe";

  import Highlight from "#lib/Highlight.svelte";
  import { sourceIcon } from "#lib/source-icons";
  import { SOURCE_TYPES } from "#lib/tauri";

  interface Props extends DocumentCardData {
    /** Terms to mark in the title and snippet (search results). */
    highlightQuery?: string;
    /** When provided, category chips act as filter toggles; otherwise static. */
    onCategoryClick?: (category: Category) => void;
    /** Categories currently active as filters, highlighted on matching chips. */
    selectedCategories?: Category[];
  }

  let {
    id,
    title,
    snippet,
    summary,
    sourceType,
    domain,
    url,
    capturedAt,
    categories = [],
    matched,
    score,
    distance,
    highlightQuery = "",
    onCategoryClick,
    selectedCategories = [],
  }: Props = $props();

  const displayTitle = $derived(title || url || "Untitled");
  const displaySnippet = $derived.by(() => {
    const cleaned = snippet
      ?.replace(/\s+/g, " ")
      .replace(/\s*…\s*$/, "")
      .trim();
    return cleaned || summary?.replace(/\s+/g, " ").trim() || null;
  });
  const formattedDate = $derived(capturedAt ? formatDateTime(capturedAt) : "");
  const matchedLabel = $derived(
    matched === "both"
      ? "both"
      : matched === "text"
        ? "text"
        : matched === "semantic"
          ? "semantic"
          : null,
  );
  let SourceIcon = $derived(sourceIcon(sourceType));
  const sourceLabel = $derived(
    SOURCE_TYPES.find((t) => t.value === sourceType)?.label ?? sourceType,
  );

  function categorySelected(category: Category): boolean {
    return selectedCategories.some(
      (entry) => entry.kind === category.kind && entry.label === category.label,
    );
  }
</script>

<article
  class="card-sm focus-within:border-accent/60 focus-within:outline-accent relative flex gap-3 focus-within:outline-2 focus-within:outline-offset-2"
>
  <span
    role="img"
    aria-label={sourceLabel}
    title={sourceLabel}
    class="text-muted border-line bg-panel mt-0.5 grid size-9 shrink-0 place-items-center rounded-md border"
  >
    <SourceIcon class="size-4" />
  </span>
  <div class="min-w-0 flex-1">
    <h3 class="text-base leading-snug font-semibold">
      <!-- The stretched ::after link makes the whole card clickable. -->
      <a
        href={resolve("/document/[id]", { id })}
        class="text-ink after:absolute after:inset-0 after:rounded-lg focus-visible:outline-none"
      >
        {#if highlightQuery}
          <Highlight text={displayTitle} query={highlightQuery} />
        {:else}
          {displayTitle}
        {/if}
      </a>
    </h3>
    {#if displaySnippet}
      <p class="text-ink/85 mt-1.5 line-clamp-3 text-sm leading-6 break-words">
        {#if highlightQuery}
          <Highlight text={displaySnippet} query={highlightQuery} />
        {:else}
          {displaySnippet}
        {/if}
      </p>
    {/if}
    <div
      class="border-line/60 relative z-10 mt-3 flex flex-wrap items-center gap-1.5 border-t pt-2.5 text-xs"
    >
      <Badge>{sourceLabel}</Badge>
      {#if matchedLabel}
        <Badge
          variant="accent"
          title={typeof distance === "number"
            ? `Cosine distance ${distance.toFixed(3)}`
            : typeof score === "number"
              ? `Score ${score}`
              : undefined}
        >
          {matchedLabel}{typeof distance === "number"
            ? ` · ${Math.round((1 - distance) * 100)}%`
            : ""}
        </Badge>
      {:else if typeof distance === "number"}
        <Badge variant="accent" title={`Cosine distance ${distance.toFixed(3)}`}>
          {Math.round((1 - distance) * 100)}% similar
        </Badge>
      {/if}
      {#if domain}
        <Badge><Globe class="size-3.5" aria-hidden="true" />{domain}</Badge>
      {/if}
      {#each categories as category (`${category.kind}:${category.label}`)}
        {#if onCategoryClick}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={`Filter by category ${category.label}`}
            aria-pressed={categorySelected(category)}
            onclick={() => onCategoryClick?.(category)}
          >
            <Badge
              title={category.kind}
              class={categorySelected(category)
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent"}
            >
              {category.label}
            </Badge>
          </button>
        {:else}
          <Badge title={category.kind}>{category.label}</Badge>
        {/if}
      {/each}
      {#if formattedDate}
        <span class="text-muted ml-auto">{formattedDate}</span>
      {/if}
    </div>
  </div>
  {#if url}
    <a
      href={url}
      rel="external noreferrer noopener"
      target="_blank"
      title="Open original"
      aria-label="Open original"
      class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
    >
      <ExternalLink aria-hidden="true" class="size-4" />
    </a>
  {/if}
</article>
