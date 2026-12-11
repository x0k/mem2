<script lang="ts">
  import { resolve } from "$app/paths";
  import { Badge } from "mem2-ui";
  import Globe from "~icons/lucide/globe";
  import Tags from "~icons/lucide/tags";

  import { m } from "#lib/paraglide/messages.js";

  import type { MemoryCard } from "../cards";
  import { categoryIcons } from "../category-icons";
  import { formatDateTime } from "../format";
  import { ExternalLink } from "../icons";
  import { sourceIcon } from "../source-icons";
  import type { Category } from "../types";
  import Highlight from "./Highlight.svelte";

  interface Props {
    item: MemoryCard;
    /// Terms to mark in the title and snippet.
    highlightQuery?: string;
    /// When provided, category chips act as filters; otherwise they are plain badges.
    onCategoryClick?: (category: Category) => void;
    /// When provided, the domain chip acts as a filter; otherwise it is a plain badge.
    onDomainClick?: (domain: string) => void;
    /// Categories currently active in the filters; a matching chip renders selected.
    selectedCategories?: Category[];
    /// Domain currently in the Domain filter; a matching domain chip renders selected.
    selectedDomain?: string;
  }
  let {
    item,
    highlightQuery = "",
    onCategoryClick,
    onDomainClick,
    selectedCategories = [],
    selectedDomain = "",
  }: Props = $props();
  /// Per-source glyph shown in the card's leading chip.
  let SourceIcon = $derived(sourceIcon(item.source_type));
  let domain = $derived(item.domain ?? "");
  let domainSelected = $derived(selectedDomain !== "" && selectedDomain === domain);
  let matchedLabel = $derived(
    item.matched === "both"
      ? m.card_matched_both()
      : item.matched === "text"
        ? m.card_matched_text()
        : item.matched === "semantic"
          ? m.card_matched_semantic()
          : (item.matched ?? ""),
  );
</script>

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
        {#if highlightQuery}
          <Highlight text={item.title || item.url || item.document_id} query={highlightQuery} />
        {:else}
          {item.title || item.url || item.document_id}
        {/if}
      </a>
    </h3>
    {#if item.snippet}
      <p class="text-ink/85 mt-1.5 line-clamp-3 text-sm leading-6 break-words">
        {#if highlightQuery}
          <Highlight text={item.snippet} query={highlightQuery} />
        {:else}
          {item.snippet}
        {/if}
      </p>
    {/if}
    <div
      class="border-line/60 relative z-10 mt-3 flex flex-wrap items-center gap-1.5 border-t pt-2.5 text-xs"
    >
      {#if highlightQuery}
        {#if item.matched}
          <Badge
            variant="accent"
            title={item.distance !== null && item.distance !== undefined
              ? m.card_vector_distance_title({ distance: item.distance.toFixed(3) })
              : undefined}
            >{matchedLabel}{typeof item.distance === "number"
              ? ` · ${Math.round((1 - item.distance) * 100)}%`
              : ""}</Badge
          >
        {/if}
      {:else if typeof item.distance === "number"}
        <Badge
          variant="accent"
          title={m.card_cosine_distance_title({ distance: item.distance.toFixed(3) })}
          >{m.card_percent_similar({
            percent: Math.round((1 - item.distance) * 100),
          })}</Badge
        >
      {/if}
      {#if item.domain}
        {#if onDomainClick}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={m.card_filter_by_domain({ domain })}
            onclick={() => onDomainClick?.(domain)}
          >
            <Badge
              class={domainSelected
                ? "border-accent bg-accent text-canvas font-semibold"
                : "group-hover:border-accent/50 group-hover:text-accent transition-colors"}
              ><Globe class="size-3.5" aria-hidden="true" />{item.domain}</Badge
            >
          </button>
        {:else}
          <Badge><Globe class="size-3.5" aria-hidden="true" />{item.domain}</Badge>
        {/if}
      {/if}
      {#each item.categories ?? [] as category (category.kind)}
        {const CategoryIcon = $derived(categoryIcons[category.kind] ?? Tags)}
        {const categorySelected = $derived(
          selectedCategories.some(
            (entry) => entry.kind === category.kind && entry.label === category.label,
          ),
        )}
        {#if onCategoryClick}
          <button
            type="button"
            class="group cursor-pointer"
            aria-label={m.card_filter_by_category({ kind: category.kind, label: category.label })}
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
      {#if item.embedded === false}
        <Badge variant="warn">{m.card_not_fully_embedded()}</Badge>
      {/if}
      <span class="text-muted ml-auto flex flex-wrap items-center gap-1.5">
        <span>{formatDateTime(item.captured_at)}</span>
        {#if item.chunk_ordinal !== null && item.chunk_ordinal !== undefined && item.chunk_ordinal > 0}
          <span>· {m.card_chunk({ number: item.chunk_ordinal + 1 })}</span>
        {/if}
        {#if item.word_count !== undefined}
          <span>· {m.card_word_count({ count: item.word_count })}</span>
        {/if}
      </span>
    </div>
  </div>
  {#if item.url}
    <a
      href={item.url}
      rel="external noreferrer noopener"
      target="_blank"
      title={m.common_open_original()}
      aria-label={m.common_open_original()}
      class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
    >
      <ExternalLink aria-hidden="true" class="h-4 w-4" />
    </a>
  {/if}
</article>
