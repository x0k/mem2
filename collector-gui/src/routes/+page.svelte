<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { Button, Field, IconButton, PagedList, Panel, SegmentedControl } from "mem2-ui";
  import type { PagedCardPage } from "mem2-ui/PagedList.svelte";
  import { createQuery, debounce } from "mem2-ui/task.svelte.js";
  import { type UiIcon } from "mem2-ui/types.js";
  import Blend from "~icons/lucide/blend";
  import Sparkles from "~icons/lucide/sparkles";
  import Type from "~icons/lucide/type";
  import X from "~icons/lucide/x";

  import { gotoAddSource } from "#lib/collector/tab";
  import {
    buildDocumentCardLabels,
    categoryKindLabel,
    documentToCard,
    hasLocalCollectedSource,
    hitToCard,
    sourceTypeLabel,
  } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { failureMessage, getApp } from "#lib/store.svelte";
  import {
    clientBulkDocuments,
    clientListCategories,
    clientListDocuments,
    clientSearch,
    SOURCE_TYPES,
    type BulkRequest,
    type Category,
    type CategoryKind,
    type DocumentFilters,
  } from "#lib/tauri";

  const app = getApp();
  const PAGE_SIZE = 20;

  type SearchMode = "hybrid" | "text" | "semantic";
  // Label fns are invoked in the template so they re-evaluate on a locale flip.
  const SEARCH_MODES: { value: SearchMode; label: () => string; icon: UiIcon }[] = [
    { value: "hybrid", label: () => m.search_mode_best_match(), icon: Blend },
    { value: "text", label: () => m.search_mode_exact_words(), icon: Type },
    { value: "semantic", label: () => m.search_mode_by_meaning(), icon: Sparkles },
  ];

  const CATEGORY_KIND_DEFS: { kind: CategoryKind }[] = [
    { kind: "topic" },
    { kind: "durability" },
    { kind: "language" },
  ];

  let q = $state("");
  let mode = $state<SearchMode>("hybrid");
  let sourceType = $state("");
  let domain = $state("");
  let since = $state("");
  let until = $state("");
  let selectedCategoryEntries = $state<string[]>([]);
  // Bumped after a bulk delete to restart the list for the unchanged key:
  // it is part of the PagedList requestKey below, so the shared list
  // refetches its first page and discards its loaded pages.
  let listRefresh = $state(0);
  let cardsEl = $state<HTMLDivElement | null>(null);

  function toggleCategory(kind: CategoryKind, label: string): void {
    const entry = `${kind}:${label}`;
    selectedCategoryEntries = selectedCategoryEntries.includes(entry)
      ? selectedCategoryEntries.filter((item) => item !== entry)
      : [...selectedCategoryEntries, entry];
  }
  function categorySelected(kind: CategoryKind, label: string): boolean {
    return selectedCategoryEntries.includes(`${kind}:${label}`);
  }
  function onCardCategoryClick(category: Category): void {
    toggleCategory(category.kind, category.label);
  }
  const selectedCategories = $derived.by<Category[]>(() =>
    selectedCategoryEntries.flatMap((entry) => {
      const separator = entry.indexOf(":");
      if (separator < 0) return [];
      return [
        { kind: entry.slice(0, separator) as CategoryKind, label: entry.slice(separator + 1) },
      ];
    }),
  );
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

  interface ListRequest {
    key: string;
    searching: boolean;
    q: string;
    mode: SearchMode;
    filters: DocumentFilters;
  }

  const request = $derived.by<ListRequest>(() => {
    const trimmedDomain = domain.trim();
    const filters: DocumentFilters = {};
    if (sourceType) filters.source_type = sourceType;
    if (trimmedDomain) filters.domain = trimmedDomain;
    if (since) filters.since = since;
    if (until) filters.until = until;
    if (selectedCategoryEntries.length > 0) filters.category = [...selectedCategoryEntries];
    const filterParts = [
      sourceType,
      trimmedDomain,
      since,
      until,
      ...selectedCategoryEntries.toSorted(),
    ];
    const trimmedQuery = q.trim();
    const isSearching = trimmedQuery !== "";
    return {
      key: isSearching
        ? JSON.stringify(["search", trimmedQuery, mode, ...filterParts])
        : JSON.stringify(["latest", ...filterParts]),
      searching: isSearching,
      q: trimmedQuery,
      // Mode only matters (and is only tracked) while searching, so toggling
      // it with an empty query does not refetch the latest list.
      mode: isSearching ? mode : "hybrid",
      filters,
    };
  });
  const requestKey = $derived(request.key);

  // Typing debounce for the first search page only; later pages are explicit
  // "Load more" clicks and go out immediately. The signal argument is supplied
  // by the shared list's query (abortPrevious cancels a pending debounce);
  // the Tauri wrappers themselves take no signal.
  const debouncedSearch = debounce(
    (_signal: AbortSignal, body: Parameters<typeof clientSearch>[0]) => clientSearch(body),
    () => 300,
  );

  async function fetchPage(
    signal: AbortSignal,
    req: ListRequest,
    offset: number,
    applyDebounce: boolean,
  ): Promise<PagedCardPage> {
    if (req.searching) {
      const body = { q: req.q, mode: req.mode, limit: PAGE_SIZE, offset, ...req.filters };
      const out = applyDebounce ? await debouncedSearch(signal, body) : await clientSearch(body);
      const degradedNote = out.degraded
        ? out.notes.length > 0
          ? m.search_summary_degraded_notes({ notes: out.notes.join("; ") })
          : m.search_summary_degraded()
        : "";
      const took = typeof out.took_ms === "number" ? m.search_took_ms({ tookMs: out.took_ms }) : "";
      return {
        cards: out.results.map(hitToCard),
        count: out.results.length,
        total: out.total,
        hasMore: out.offset + out.results.length < out.total,
        summary: `${m.search_results_summary({ count: out.total })}${took}${degradedNote}`,
        notes: out.degraded ? [] : (out.notes ?? []),
      };
    }
    const out = await clientListDocuments({ limit: PAGE_SIZE, offset, ...req.filters });
    return {
      cards: out.documents.map(documentToCard),
      count: out.documents.length,
      total: out.total,
      hasMore: out.documents.length === PAGE_SIZE,
      notes: [],
    };
  }

  // The shared list's loader. Connection readiness gates it: until ready,
  // an empty page is returned and nothing renders behind the first-run
  // modal (the readiness flag is part of the requestKey passed below, so
  // flipping it restarts the list). The Tauri wrappers take no signal.
  async function loadPage(signal: AbortSignal, offset: number): Promise<PagedCardPage> {
    if (!app.connectionReady) {
      return { cards: [], count: 0, total: 0, hasMore: false };
    }
    return fetchPage(signal, request, offset, offset === 0);
  }

  const categoriesQuery = createQuery({
    timeoutMs: 120_000,
    execute: async (_signal: AbortSignal, ready: boolean) =>
      ready ? await clientListCategories() : { categories: [] },
    initialValue: { categories: [] },
    deps: (): [boolean] => [app.connectionReady],
  });

  const usedCategories = $derived(categoriesQuery.current?.categories ?? []);
  const categoryGroups = $derived.by(() => {
    const known = CATEGORY_KIND_DEFS.map((def) => ({
      kind: def.kind,
      label: categoryKindLabel(def.kind),
      items: usedCategories.filter((entry) => entry.kind === def.kind),
    })).filter((group) => group.items.length > 0);
    const knownKinds = CATEGORY_KIND_DEFS.map((def) => def.kind as string);
    const extraKinds = usedCategories
      .map((entry) => entry.kind as string)
      .filter((kind, index, all) => all.indexOf(kind) === index && !knownKinds.includes(kind))
      .toSorted();
    const extra = extraKinds.map((kind) => ({
      kind: kind as CategoryKind,
      label: kind,
      items: usedCategories.filter((entry) => entry.kind === kind),
    }));
    return [...known, ...extra];
  });

  const highlightQuery = $derived(searching ? q.trim() : "");

  /// The current request as the `query` selection of a bulk delete: the
  /// search text and mode while searching, the filters always.
  function bulkDeleteQuery(excludeIds: string[]): BulkRequest {
    return {
      operation: "delete",
      query: request.searching
        ? { q: request.q, mode: request.mode, ...request.filters }
        : { ...request.filters },
      exclude_ids: excludeIds,
    };
  }
</script>

<div class="absolute inset-0 flex min-h-0 flex-col gap-3">
  <Panel class="shrink-0">
    <form class="space-y-4" onsubmit={(event) => event.preventDefault()}>
      <div class="flex flex-wrap items-start gap-2">
        <Field label={m.search_label()} forId="client-search" class="min-w-64 flex-1">
          <input
            id="client-search"
            type="search"
            class="field text-base"
            placeholder={m.search_placeholder()}
            aria-label={m.search_input_aria_label()}
            bind:value={q}
          />
        </Field>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]"
            >{SEARCH_MODES.find((entry) => entry.value === mode)?.label() ??
              m.search_mode_label_fallback()}</span
          >
          <SegmentedControl
            variant="field"
            ariaLabel={m.search_mode_aria_label()}
            bind:value={mode}
            options={SEARCH_MODES.map((entry) => ({
              value: entry.value,
              label: entry.label(),
              icon: entry.icon,
              iconOnly: true,
            }))}
          />
        </div>
      </div>

      <div class="flex flex-wrap items-start gap-2">
        <div class="grid min-w-64 flex-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          <Field label={m.search_type_label()}>
            <select bind:value={sourceType} aria-label={m.search_type_label()}>
              <option value="">{m.search_type_any()}</option>
              {#each SOURCE_TYPES as source (source.value)}
                <option value={source.value}>{sourceTypeLabel(source.value)}</option>
              {/each}
            </select>
          </Field>
          <Field label={m.search_domain_label()}>
            <input
              placeholder="example.org"
              aria-label={m.search_domain_label()}
              bind:value={domain}
            />
          </Field>
          <Field label={m.search_captured_after_label()}>
            <input type="date" aria-label={m.search_captured_after_label()} bind:value={since} />
          </Field>
          <Field label={m.search_captured_before_label()}>
            <input type="date" aria-label={m.search_captured_before_label()} bind:value={until} />
          </Field>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">{m.search_clear_label()}</span>
          <div class="flex h-[38px] items-center">
            <IconButton
              size="md"
              title={m.search_clear_filters()}
              aria-label={m.search_clear_filters()}
              disabled={!filtering}
              onclick={clearFilters}
            >
              <X class="size-5" aria-hidden="true" />
            </IconButton>
          </div>
        </div>
      </div>

      {#if categoriesQuery.isFailed}
        <p class="text-err text-sm">
          {m.search_categories_load_failed()}
          <button
            type="button"
            class="cursor-pointer underline underline-offset-2"
            onclick={() => categoriesQuery.run(app.connectionReady)}>{m.search_retry()}</button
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
                  class={`focus-visible:outline-accent cursor-pointer rounded-full border px-2.5 py-1.5 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 ${
                    categorySelected(entry.kind, entry.label)
                      ? "border-accent bg-accent text-canvas font-semibold"
                      : "border-line bg-panel-2 text-ink/85 hover:border-accent/50 hover:text-accent"
                  }`}
                >
                  {entry.label}<span class="ml-1 tabular-nums opacity-60">{entry.count}</span>
                </button>
              {/each}
            </div>
          {/each}
        </div>
      {/if}
    </form>
  </Panel>

  <section aria-labelledby="memory-list-title" class="flex min-h-0 flex-1 flex-col">
    <div bind:this={cardsEl} class="min-h-0 flex-1 overflow-y-auto">
      <PagedList
        requestKey={`${requestKey}:${app.connectionReady}:${listRefresh}`}
        {loadPage}
        labels={{
          loading: m.search_loading(),
          retry: m.search_retry(),
          loadMore: m.search_load_more(),
          noMoreResults: m.search_no_more_results(),
          selectAll: m.search_select_all(),
          selectAllMatching: m.search_select_all_matching(),
          selectedCount: (count) => m.search_selected_count({ count }),
          selectDocument: (title) => m.search_select_document({ title }),
          actions: m.search_actions(),
          bulkDeleteAction: m.search_bulk_delete_action(),
          bulkDeleteConfirmMessage: (count) => m.search_bulk_delete_confirm_message({ count }),
          bulkDeleteConfirmLabel: m.search_bulk_delete_confirm_label(),
        }}
        cardLabels={buildDocumentCardLabels()}
        failureText={failureMessage}
        {highlightQuery}
        onCategoryClick={onCardCategoryClick}
        onDomainClick={(d) => {
          domain = domain.trim() === d ? "" : d;
        }}
        {selectedCategories}
        selectedDomain={domain}
        selectable
        scrollRoot={() => cardsEl}
        onOpenFileForCard={(card) =>
          hasLocalCollectedSource(card.externalId, app.config?.sources ?? [])
            ? (id) => app.openCollectedFile(id)
            : undefined}
        onBulkDelete={async (_signal, selection) => {
          if (selection.kind === "ids") {
            await clientBulkDocuments({ operation: "delete", ids: selection.ids });
          } else {
            await clientBulkDocuments(bulkDeleteQuery(selection.excludeIds));
          }
          // Restart the list so deleted cards disappear (the request key
          // changes, which also clears the selection).
          listRefresh += 1;
        }}
      >
        {#snippet emptyState()}
          {#if app.connectionReady}
            {#if searching || filtering}
              <p class="text-muted mt-3 text-sm leading-6">{m.search_empty_no_match()}</p>
            {:else}
              <Panel class="shrink-0">
                <p class="text-muted text-sm">
                  {m.search_empty_panel_description()}
                </p>
                <div class="mt-3 flex flex-wrap gap-2">
                  <Button variant="primary" onclick={() => void goto(resolve("/capture"))}
                    >{m.search_empty_capture_text()}</Button
                  >
                  <Button onclick={() => void goto(resolve("/capture?mode=file"))}
                    >{m.search_empty_drop_file()}</Button
                  >
                  <Button onclick={() => gotoAddSource()}>{m.search_empty_add_source()}</Button>
                </div>
              </Panel>
            {/if}
          {/if}
        {/snippet}
      </PagedList>
    </div>
  </section>
</div>
