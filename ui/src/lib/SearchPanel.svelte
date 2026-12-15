<script lang="ts" module>
  import type { Snippet } from "svelte";

  import type {
    DiscoverCaptureOutcome,
    DiscoverCapturePayload,
    DiscoverLabels,
    DiscoverResponseData,
  } from "./DiscoverPanel.svelte";
  import type { DocumentCardData, DocumentCardLabels } from "./DocumentCard.svelte";
  import type { BulkDeleteSelection, PagedCardPage, PagedListLabels } from "./PagedList.svelte";
  import type { CategoryKind } from "./types";

  export type SearchMode = "hybrid" | "text" | "semantic";

  /** The filter vocabulary shared by search and the document list. */
  export interface SearchFilters {
    source_type?: string;
    domain?: string;
    since?: string;
    until?: string;
    category?: string[];
  }

  /**
   * One list request, as the panel derives it from its form state and
   * hands it to the host loader and bulk-delete handler. `mode` is only
   * meaningful while `searching` (toggling it with an empty query does
   * not refetch the latest list); the panel reports `"hybrid"` otherwise.
   */
  export interface SearchRequest {
    searching: boolean;
    q: string;
    mode: SearchMode;
    filters: SearchFilters;
  }

  /** Loads one page for the panel's current request, in card shape. */
  export type SearchPageLoader = (
    signal: AbortSignal,
    request: SearchRequest,
    offset: number,
  ) => Promise<PagedCardPage>;

  /** One used category label with its document count. */
  export interface CategoryCountData {
    kind: string;
    label: string;
    count: number;
  }

  /** Host-localized copy for everything the search form renders itself. */
  export interface SearchLabels {
    modeLabel: string;
    modeHybrid: string;
    modeText: string;
    modeSemantic: string;
    searchLabel: string;
    searchPlaceholder: string;
    searchInputAriaLabel: string;
    sourceLabel: string;
    sourceAny: string;
    domainLabel: string;
    sinceLabel: string;
    untilLabel: string;
    clearLabel: string;
    clearFilters: string;
    webResultsLabel: string;
    discoverOff: string;
    discoverBelow: string;
    discoverBelowShort: string;
    discoverColumns: string;
    discoverColumnsShort: string;
    /** List heading while searching; omit both titles for no heading. */
    resultsTitle?: string;
    latestTitle?: string;
    /** Categories-load failure row; omit to hide chips silently on failure. */
    categoriesLoadFailed?: string;
    retry?: string;
  }

  /** What a host's `emptyState` snippet receives about the current list. */
  export interface SearchEmptyState {
    searching: boolean;
    filtering: boolean;
    enabled: boolean;
  }

  export type { BulkDeleteSelection, PagedCardPage, PagedListLabels };
</script>

<script lang="ts">
  import Blend from "~icons/lucide/blend";
  import Columns2 from "~icons/lucide/columns-2";
  import PowerOff from "~icons/lucide/power-off";
  import Rows2 from "~icons/lucide/rows-2";
  import Sparkles from "~icons/lucide/sparkles";
  import Type from "~icons/lucide/type";
  import X from "~icons/lucide/x";

  import DiscoverPanel from "./DiscoverPanel.svelte";
  import Field from "./Field.svelte";
  import IconButton from "./IconButton.svelte";
  import PagedList from "./PagedList.svelte";
  import Panel from "./Panel.svelte";
  import SegmentedControl from "./SegmentedControl.svelte";
  import { createQuery, debounce, type FailedTask } from "./task.svelte.js";
  import type { UiIcon } from "./types";

  interface Props {
    /// Host-localized copy for the form chrome.
    labels: SearchLabels;
    /// Host-localized copy for the results list chrome.
    listLabels: PagedListLabels;
    /// Host-localized copy for each card's chrome.
    cardLabels: DocumentCardLabels;
    /// Loads one page; the panel debounces the first search page (300ms)
    /// and gates calls on `enabled`, so hosts stay transport-only.
    loadPage: SearchPageLoader;
    /// Used category labels (count >= 1). Called with the panel's signal;
    /// a transport without one may ignore it.
    listCategories: (signal: AbortSignal) => Promise<{ categories: CategoryCountData[] }>;
    /// Known category kinds in display order; labels for their group
    /// headings come from `categoryKindLabel`, and any other kind the
    /// server returns renders after them under its raw kind name.
    categoryKinds: readonly string[];
    categoryKindLabel: (kind: string) => string;
    /// Source-type filter options (`value` sent to the server, `label` shown).
    sourceTypes: readonly { value: string; label: string }[];
    /// Deletes the captured selection for the panel's current request.
    onBulkDelete: (
      signal: AbortSignal,
      selection: BulkDeleteSelection,
      request: SearchRequest,
    ) => Promise<void>;
    /// Formats a failed page load / web search for display.
    failureText: (failure: FailedTask<unknown>) => string;
    /// Formats a failed web-result capture for display.
    errorText: (error: unknown) => string;
    /// One web-search call for the mounted DiscoverPanel.
    discover: (
      body: { query: string; max_results: number },
      signal: AbortSignal,
    ) => Promise<DiscoverResponseData>;
    /// Captures one web result's excerpt as a new memory.
    captureResult: (payload: DiscoverCapturePayload) => Promise<DiscoverCaptureOutcome>;
    /// Host-localized copy for the DiscoverPanel chrome.
    discoverLabels: DiscoverLabels;
    /// Connection readiness gate: while false, nothing loads (empty page,
    /// no categories, no web search) and flipping it restarts the list.
    enabled?: boolean;
    /// Full-height app layout: the results area fills the remaining
    /// height instead of the host page scrolling. The panel then owns
    /// the card list's scroll container (a viewport sentinel inside a
    /// fixed frame would never fire) and caps the below-mode discover
    /// panel in its own scroll area.
    fillHeight?: boolean;
    /// Categories query timeout (the GUI's Tauri proxy gets a long one).
    categoriesTimeoutMs?: number;
    /// Card date formatter passthrough (defaults to the shared one).
    formatDate?: (value: string | null | undefined) => string;
    /// Authorization-failure recognizer passthrough.
    unauthorized?: (error: unknown) => boolean;
    /// Link shown next to an authorization error, passthrough.
    errorAction?: { href: string; label: string };
    /// Per-card local-file action passthrough.
    onOpenFileForCard?: (card: DocumentCardData) => ((externalId: string) => void) | undefined;
    /// Called after a card chip toggles a filter (e.g. scroll to top).
    afterChipToggle?: () => void;
    /// Rendered when the list is empty; receives the current
    /// searching/filtering/enabled state to pick its copy.
    emptyState: Snippet<[SearchEmptyState]>;
  }
  let {
    labels,
    listLabels,
    cardLabels,
    loadPage,
    listCategories,
    categoryKinds,
    categoryKindLabel,
    sourceTypes,
    onBulkDelete,
    failureText,
    errorText,
    discover,
    captureResult,
    discoverLabels,
    enabled = true,
    fillHeight = false,
    categoriesTimeoutMs,
    formatDate,
    unauthorized,
    errorAction,
    onOpenFileForCard,
    afterChipToggle,
    emptyState,
  }: Props = $props();

  const SEARCH_MODES: { value: SearchMode; icon: UiIcon }[] = [
    { value: "hybrid", icon: Blend },
    { value: "text", icon: Type },
    { value: "semantic", icon: Sparkles },
  ];
  function modeLabel(value: SearchMode): string {
    return value === "hybrid"
      ? labels.modeHybrid
      : value === "text"
        ? labels.modeText
        : labels.modeSemantic;
  }

  /// Discover is one three-state icon toggle — off, below the memory cards,
  /// or beside them — persisted as a single localStorage value. Full-sentence
  /// labels stay the icon buttons' accessible names; the short label is the
  /// visible caption. A first visit starts off; storage failures (private
  /// mode, quotas) only mean the choice is forgotten on the next visit, never
  /// an error worth showing.
  const DISCOVER_MODES: {
    value: DiscoverMode;
    label: () => string;
    shortLabel: () => string;
    icon: UiIcon;
  }[] = [
    {
      value: "off",
      label: () => labels.discoverOff,
      shortLabel: () => labels.discoverOff,
      icon: PowerOff,
    },
    {
      value: "below",
      label: () => labels.discoverBelow,
      shortLabel: () => labels.discoverBelowShort,
      icon: Rows2,
    },
    {
      value: "columns",
      label: () => labels.discoverColumns,
      shortLabel: () => labels.discoverColumnsShort,
      icon: Columns2,
    },
  ];
  type DiscoverMode = "off" | "below" | "columns";
  const DISCOVER_KEY = "mem2.discover.mode";
  function storedDiscoverMode(): DiscoverMode {
    try {
      const value = localStorage.getItem(DISCOVER_KEY);
      return DISCOVER_MODES.some((entry) => entry.value === value)
        ? (value as DiscoverMode)
        : "off";
    } catch {
      return "off";
    }
  }
  let discoverMode = $state<DiscoverMode>(storedDiscoverMode());
  let discoverEnabled = $derived(discoverMode !== "off");
  let twoColumns = $derived(discoverMode === "columns");
  function setDiscoverMode(value: DiscoverMode): void {
    discoverMode = value;
    try {
      localStorage.setItem(DISCOVER_KEY, value);
    } catch {
      // see above
    }
  }

  let q = $state("");
  let mode = $state<SearchMode>("hybrid");
  let sourceType = $state("");
  let domain = $state("");
  let since = $state("");
  let until = $state("");
  /// Selected category filters as `kind:label` entries.
  let selectedCategoryEntries = $state<string[]>([]);
  // Bumped after a bulk delete or a web-result capture, so the list
  // restarts for the unchanged request (it is part of the request key
  // below, which also clears the selection).
  let listRefresh = $state(0);
  let scrollEl = $state<HTMLDivElement | null>(null);

  function toggleCategory(kind: string, label: string): void {
    const entry = `${kind}:${label}`;
    selectedCategoryEntries = selectedCategoryEntries.includes(entry)
      ? selectedCategoryEntries.filter((item) => item !== entry)
      : [...selectedCategoryEntries, entry];
  }
  function categorySelected(kind: string, label: string): boolean {
    return selectedCategoryEntries.includes(`${kind}:${label}`);
  }
  /// Active category filters as `{kind, label}` pairs, for highlighting card chips.
  const selectedCategories = $derived.by(() =>
    selectedCategoryEntries.flatMap((entry) => {
      const separator = entry.indexOf(":");
      if (separator < 0) return [];
      return [
        { kind: entry.slice(0, separator) as CategoryKind, label: entry.slice(separator + 1) },
      ];
    }),
  );
  /// Resets the filter fields but keeps the query, so the same search can be
  /// widened without retyping it.
  function clearFilters(): void {
    sourceType = "";
    domain = "";
    since = "";
    until = "";
    selectedCategoryEntries = [];
  }
  const filtering = $derived(
    Boolean(sourceType || domain.trim() || since || until || selectedCategoryEntries.length > 0),
  );
  const searching = $derived(q.trim() !== "");

  const currentRequest = $derived.by<SearchRequest>(() => {
    const filters: SearchFilters = {};
    const trimmedDomain = domain.trim();
    if (sourceType) filters.source_type = sourceType;
    if (trimmedDomain) filters.domain = trimmedDomain;
    if (since) filters.since = since;
    if (until) filters.until = until;
    if (selectedCategoryEntries.length > 0) filters.category = [...selectedCategoryEntries];
    const trimmedQuery = q.trim();
    const isSearching = trimmedQuery !== "";
    return {
      searching: isSearching,
      q: trimmedQuery,
      // Mode only matters (and is only tracked) while searching, so toggling
      // it with an empty query does not refetch the latest list.
      mode: isSearching ? mode : "hybrid",
      filters,
    };
  });

  /// One cursor, one list: the key decides which source the list pages through.
  const requestKey = $derived.by(() => {
    const req = currentRequest;
    const filterParts = [
      sourceType,
      domain.trim(),
      since,
      until,
      ...selectedCategoryEntries.toSorted(),
    ];
    return JSON.stringify([
      req.searching ? "search" : "latest",
      ...(req.searching ? [req.q, req.mode] : []),
      listRefresh,
      enabled,
      ...filterParts,
    ]);
  });

  // Typing debounce for the first search page only; later pages are explicit
  // requests (scroll or button), so they go out immediately. Aborting the
  // previous run cancels a pending debounce; a transport that cannot abort
  // (the GUI's Tauri invoke) may ignore the signal — the list's query
  // discards stale answers either way.
  const debouncedLoad = debounce(
    (signal: AbortSignal, req: SearchRequest, offset: number) => loadPage(signal, req, offset),
    () => 300,
  );
  async function loadInternal(signal: AbortSignal, offset: number): Promise<PagedCardPage> {
    if (!enabled) {
      return { cards: [], count: 0, total: 0, hasMore: false };
    }
    const req = currentRequest;
    return offset > 0 ? loadPage(signal, req, offset) : debouncedLoad(signal, req, offset);
  }

  /// Used labels only (count >= 1), fetched once per readiness flip.
  const categoriesQuery = createQuery({
    get timeoutMs() {
      return categoriesTimeoutMs;
    },
    execute: (signal: AbortSignal, on: boolean) =>
      on ? listCategories(signal) : Promise.resolve({ categories: [] }),
    initialValue: { categories: [] as CategoryCountData[] },
    deps: (): [boolean] => [enabled],
  });
  const usedCategories = $derived(categoriesQuery.current?.categories ?? []);
  const categoryGroups = $derived.by(() => {
    const known = categoryKinds
      .map((kind) => ({
        kind,
        label: categoryKindLabel(kind),
        items: usedCategories.filter((entry) => entry.kind === kind),
      }))
      .filter((group) => group.items.length > 0);
    const extraKinds = usedCategories
      .map((entry) => entry.kind)
      .filter((kind, index, all) => all.indexOf(kind) === index && !categoryKinds.includes(kind))
      .toSorted();
    const extra = extraKinds.map((kind) => ({
      kind,
      label: kind,
      items: usedCategories.filter((entry) => entry.kind === kind),
    }));
    return [...known, ...extra];
  });

  const highlightQuery = $derived(searching ? q.trim() : "");
  const listTitle = $derived(
    labels.resultsTitle !== undefined || labels.latestTitle !== undefined
      ? searching
        ? labels.resultsTitle
        : labels.latestTitle
      : undefined,
  );
  const showDiscover = $derived(discoverEnabled && searching && enabled);
  const twoColumnLayout = $derived(showDiscover && twoColumns);
</script>

<Panel class={fillHeight ? "shrink-0" : undefined}>
  <form class="space-y-4" onsubmit={(event) => event.preventDefault()}>
    <!-- Search field row: every cell is label on top, control below. The
         row stretches (not start-aligned) and the toggles flex to fill
         their cell, so they always match the search input's rendered
         height — text inputs otherwise size from font metrics that
         differ between engines (WebKitGTK inherits a larger line box),
         which a fixed-height variant cannot track. -->
    <div class="flex flex-wrap items-stretch gap-2">
      <div class="flex flex-col gap-1.5">
        <span class="text-muted text-[13px]">{modeLabel(mode)}</span>
        <SegmentedControl
          variant="field"
          class="flex-1"
          ariaLabel={labels.modeLabel}
          bind:value={mode}
          options={SEARCH_MODES.map((entry) => ({
            value: entry.value,
            label: modeLabel(entry.value),
            icon: entry.icon,
            iconOnly: true,
          }))}
        />
      </div>
      <div class="flex min-w-64 flex-1 flex-col gap-1.5">
        <span class="text-muted text-[13px]">{labels.searchLabel}</span>
        <!-- Self-contained control styling (the Field.svelte precedent):
             the host-global `.field` name collides with the extension's
             scoped `.field` wrappers, so shared components never use it. -->
        <input
          type="search"
          class="border-line bg-canvas text-ink placeholder:text-muted/70 h-[42px] w-full rounded-md border px-3 py-2 text-sm"
          placeholder={labels.searchPlaceholder}
          aria-label={labels.searchInputAriaLabel}
          bind:value={q}
        />
      </div>
      <div class="flex flex-col gap-1.5">
        <span class="text-muted text-[13px]"
          >{DISCOVER_MODES.find((entry) => entry.value === discoverMode)?.shortLabel() ??
            labels.webResultsLabel}</span
        >
        <SegmentedControl
          variant="field"
          class="flex-1"
          ariaLabel={labels.webResultsLabel}
          bind:value={() => discoverMode, setDiscoverMode}
          options={DISCOVER_MODES.map((entry) => ({
            value: entry.value,
            label: entry.shortLabel(),
            ariaLabel: entry.label(),
            icon: entry.icon,
            iconOnly: true,
          }))}
        />
      </div>
    </div>

    <div class="space-y-8">
      <!-- Filters row: the four fields, then clear at the end. -->
      <div class="flex flex-wrap items-start gap-2">
        <div class="grid min-w-64 flex-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          <Field label={labels.sourceLabel}>
            <select bind:value={sourceType} aria-label={labels.sourceLabel}>
              <option value="">{labels.sourceAny}</option>
              {#each sourceTypes as source (source.value)}
                <option value={source.value}>{source.label}</option>
              {/each}
            </select>
          </Field>
          <Field label={labels.domainLabel}>
            <input placeholder="example.org" aria-label={labels.domainLabel} bind:value={domain} />
          </Field>
          <Field label={labels.sinceLabel}>
            <input type="date" aria-label={labels.sinceLabel} bind:value={since} />
          </Field>
          <Field label={labels.untilLabel}>
            <input type="date" aria-label={labels.untilLabel} bind:value={until} />
          </Field>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">{labels.clearLabel}</span>
          <div class="flex h-[38px] items-center">
            <IconButton
              size="md"
              title={labels.clearFilters}
              aria-label={labels.clearFilters}
              disabled={!filtering}
              onclick={clearFilters}
            >
              <X class="size-5" aria-hidden="true" />
            </IconButton>
          </div>
        </div>
      </div>

      {#if categoriesQuery.isFailed && labels.categoriesLoadFailed !== undefined}
        <p class="text-err text-sm">
          {labels.categoriesLoadFailed}
          <button
            type="button"
            class="cursor-pointer underline underline-offset-2"
            onclick={() => categoriesQuery.run(enabled)}>{labels.retry}</button
          >
        </p>
      {:else if categoryGroups.length > 0}
        <div class="flex flex-wrap items-center justify-center gap-x-5 gap-y-1.5">
          {#each categoryGroups as group (group.kind)}
            <div class="flex flex-wrap items-center justify-center gap-1.5">
              <span class="text-muted mr-1 text-xs font-medium">{group.label}</span>
              {#each group.items as entry (`${entry.kind}:${entry.label}`)}
                <button
                  type="button"
                  aria-pressed={categorySelected(entry.kind, entry.label)}
                  onclick={() => toggleCategory(entry.kind, entry.label)}
                  class={`focus-visible:outline-accent cursor-pointer rounded-full border px-2.5 py-1.5 text-xs font-medium transition-colors focus-visible:outline-offset-2 ${
                    categorySelected(entry.kind, entry.label)
                      ? "border-accent bg-accent text-canvas font-semibold"
                      : "border-line bg-panel-2 text-ink/85 hover:border-accent/50 hover:text-ink"
                  }`}
                >
                  {entry.label}<span class="ml-1 tabular-nums opacity-60">{entry.count}</span>
                </button>
              {/each}
            </div>
          {/each}
        </div>
      {/if}
    </div>
  </form>
</Panel>

{#snippet emptyStateAdapter()}
  {@render emptyState({ searching, filtering, enabled })}
{/snippet}

{#snippet listSnippet()}
  <PagedList
    title={listTitle}
    selectable
    labels={listLabels}
    {cardLabels}
    {failureText}
    {formatDate}
    {unauthorized}
    {errorAction}
    onBulkDelete={async (signal, selection) => {
      await onBulkDelete(signal, selection, currentRequest);
      // Restart the list so deleted cards disappear (the request key
      // changes, which also clears the selection).
      listRefresh += 1;
    }}
    {requestKey}
    loadPage={loadInternal}
    {highlightQuery}
    emptyState={emptyStateAdapter}
    onCategoryClick={(category) => {
      toggleCategory(category.kind, category.label);
      afterChipToggle?.();
    }}
    onDomainClick={(clickedDomain) => {
      domain = domain.trim() === clickedDomain ? "" : clickedDomain;
      afterChipToggle?.();
    }}
    {selectedCategories}
    selectedDomain={domain}
    {onOpenFileForCard}
    scrollRoot={fillHeight ? () => scrollEl : undefined}
  />
{/snippet}

<!-- One results row whose class alone picks the layout, so toggling it does
     not remount (and refetch) either list. The panel mounts DiscoverPanel
     only while a web search should be on screen — visibility is this
     component's own layout decision, not the panel's. Stacked: web results
     below the memory cards. Two columns: beside them — but only once a
     query exists; before that the memory list keeps the full width instead
     of sitting in a half-empty grid. -->
<div
  class={twoColumnLayout
    ? fillHeight
      ? "grid min-h-0 flex-1 grid-rows-1 gap-3 lg:grid-cols-2"
      : "grid items-start gap-6 lg:grid-cols-2"
    : fillHeight
      ? "flex min-h-0 flex-1 flex-col gap-3"
      : "space-y-4"}
>
  <section
    aria-labelledby="memory-list-title"
    class={fillHeight ? "flex min-h-0 min-w-0 flex-1 flex-col" : undefined}
  >
    {#if fillHeight}
      <div bind:this={scrollEl} class="min-h-0 flex-1 overflow-y-auto">
        {@render listSnippet()}
      </div>
    {:else}
      {@render listSnippet()}
    {/if}
  </section>
  {#if showDiscover}
    {#if fillHeight}
      <div class={twoColumns ? "min-h-0 overflow-y-auto" : "max-h-[45%] shrink-0 overflow-y-auto"}>
        <DiscoverPanel
          query={q}
          labels={discoverLabels}
          {discover}
          {captureResult}
          {failureText}
          {errorText}
          onCaptured={() => (listRefresh += 1)}
        />
      </div>
    {:else}
      <DiscoverPanel
        query={q}
        labels={discoverLabels}
        {discover}
        {captureResult}
        {failureText}
        {errorText}
        onCaptured={() => (listRefresh += 1)}
      />
    {/if}
  {/if}
</div>
