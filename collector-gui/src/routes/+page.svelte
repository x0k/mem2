<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import {
    Alert,
    Button,
    DocumentCard,
    Field,
    IconButton,
    Panel,
    SegmentedControl,
    Spinner,
  } from "mem2-ui";
  import { createQuery, createTask, debounce } from "mem2-ui/task.svelte.js";
  import { type UiIcon } from "mem2-ui/types.js";
  import { tick } from "svelte";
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
    type DocumentCardData,
  } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { failureMessage, getApp } from "#lib/store.svelte";
  import {
    clientListCategories,
    clientListDocuments,
    clientSearch,
    SOURCE_TYPES,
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
  // Bumped by Retry to re-run the first-page query for the unchanged key.
  let firstPageToken = $state(0);
  let loadMoreError = $state("");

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

  interface LoadedPage {
    key: string;
    offset: number;
    cards: DocumentCardData[];
    /** Rows returned by the server before de-duplication, so the cursor advances. */
    count: number;
    hasMore: boolean;
    total?: number;
    tookMs?: number;
    degraded?: boolean;
    notes: string[];
  }
  interface LoadedPageResult {
    key: string;
    offset: number;
    page: LoadedPage;
  }

  async function fetchPage(
    signal: AbortSignal,
    req: ListRequest,
    offset: number,
    applyDebounce: boolean,
  ): Promise<LoadedPage> {
    if (req.searching) {
      const body = { q: req.q, mode: req.mode, limit: PAGE_SIZE, offset, ...req.filters };
      const out = applyDebounce ? await debouncedSearch(signal, body) : await clientSearch(body);
      return {
        key: req.key,
        offset,
        cards: out.results.map(hitToCard),
        count: out.results.length,
        hasMore: out.offset + out.results.length < out.total,
        total: out.total,
        tookMs: out.took_ms,
        degraded: out.degraded,
        notes: out.notes ?? [],
      };
    }
    const out = await clientListDocuments({ limit: PAGE_SIZE, offset, ...req.filters });
    return {
      key: req.key,
      offset,
      cards: out.documents.map(documentToCard),
      count: out.documents.length,
      hasMore: out.documents.length === PAGE_SIZE,
      notes: [],
    };
  }

  // Typing debounce for the first search page only; later pages are explicit
  // "Load more" clicks and go out immediately. The signal argument is supplied
  // by createQuery/createTask (abortPrevious cancels a pending debounce);
  // the Tauri wrappers themselves take no signal.
  const debouncedSearch = debounce(
    (_signal: AbortSignal, body: Parameters<typeof clientSearch>[0]) => clientSearch(body),
    () => 300,
  );

  // Extra pages ("Load more") keyed by request key. Displayed items are
  // derived from this record compared against the current key (below), so a
  // stale page arriving after the query/filters changed is simply ignored —
  // no state is synchronised inside $effect.
  let extraPages = $state<Record<string, LoadedPage[]>>({});

  // First page: gated on connectionReady in deps. When not ready, execute
  // returns a sentinel whose key never matches the current request key, so no
  // API call fires behind the first-run modal and nothing renders as a result.
  const NOT_READY_KEY = "__not_ready__";
  const firstPageQuery = createQuery({
    timeoutMs: 120_000,
    execute: async (
      _signal: AbortSignal,
      req: ListRequest,
      ready: boolean,
      _token: number,
    ): Promise<LoadedPage> => {
      if (!ready) {
        return { key: NOT_READY_KEY, offset: 0, cards: [], count: 0, hasMore: false, notes: [] };
      }
      return fetchPage(_signal, req, 0, true);
    },
    deps: (): [ListRequest, boolean, number] => [request, app.connectionReady, firstPageToken],
    onSuccess: () => {
      void fillViewport();
    },
  });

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

  const LOAD_MARGIN = 400;
  let sentinel: HTMLDivElement | null = null;
  let cardsEl = $state<HTMLDivElement | null>(null);

  const loadMoreTask = createTask({
    timeoutMs: 120_000,
    execute: async (
      _signal: AbortSignal,
      req: ListRequest,
      offset: number,
    ): Promise<LoadedPageResult> => {
      const page = await fetchPage(_signal, req, offset, false);
      return { key: req.key, offset, page };
    },
    onSuccess: ({ key, page }) => {
      const grew = page.cards.filter(
        (card) => !displayedCards.some((displayed) => displayed.id === card.id),
      ).length;
      extraPages[key] = [...(extraPages[key] ?? []), page];
      loadMoreError = "";
      if (grew > 0) void fillViewport();
    },
    onFailure: (failure) => {
      loadMoreError = failureMessage(failure);
    },
  });

  const currentFirstPage = $derived.by(() => {
    const page = firstPageQuery.current;
    return page && page.key === requestKey ? page : null;
  });
  const extraForRequest = $derived(extraPages[requestKey] ?? []);
  const displayedCards = $derived.by(() => {
    if (!currentFirstPage) return [] as DocumentCardData[];
    const seen: Record<string, boolean> = {};
    const cards: DocumentCardData[] = [];
    for (const card of [
      ...currentFirstPage.cards,
      ...extraForRequest.flatMap((page) => page.cards),
    ]) {
      if (seen[card.id]) continue;
      seen[card.id] = true;
      cards.push(card);
    }
    return cards;
  });
  const lastPage = $derived(extraForRequest.at(-1) ?? currentFirstPage);
  const hasMore = $derived(lastPage?.hasMore ?? false);
  const nextOffset = $derived(lastPage ? lastPage.offset + lastPage.count : 0);
  const firstPageError = $derived.by(() => {
    if (!app.connectionReady) return "";
    const failure = firstPageQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureMessage(failure);
  });
  const firstLoading = $derived(
    app.connectionReady && !currentFirstPage && firstPageQuery.isProcessing,
  );
  const searchSummary = $derived.by(() => {
    if (!searching || !lastPage || typeof lastPage.total !== "number") return "";
    const degradedNote = lastPage.degraded
      ? lastPage.notes.length > 0
        ? m.search_summary_degraded_notes({ notes: lastPage.notes.join("; ") })
        : m.search_summary_degraded()
      : "";
    const took =
      typeof lastPage.tookMs === "number" ? m.search_took_ms({ tookMs: lastPage.tookMs }) : "";
    return `${m.search_results_summary({ count: lastPage.total })}${took}${degradedNote}`;
  });
  const searchNotes = $derived(
    searching && lastPage && !lastPage.degraded ? (lastPage.notes ?? []) : [],
  );
  const emptyText = $derived(
    searching || filtering ? m.search_empty_no_match() : m.search_empty_no_memories(),
  );
  const showEmpty = $derived(
    app.connectionReady &&
      !firstLoading &&
      !firstPageError &&
      currentFirstPage !== null &&
      displayedCards.length === 0,
  );
  const showTrueEmpty = $derived(showEmpty && !searching && !filtering);
  const highlightQuery = $derived(searching ? q.trim() : "");

  function loadMore(): void {
    if (!app.connectionReady || loadMoreTask.isProcessing || !hasMore || !currentFirstPage) return;
    loadMoreError = "";
    loadMoreTask.run(request, nextOffset);
  }
  async function fillViewport(): Promise<void> {
    await tick();
    if (!sentinel || !cardsEl || !hasMore || loadMoreTask.isProcessing) return;
    const container = cardsEl.getBoundingClientRect();
    if (sentinel.getBoundingClientRect().top <= container.bottom + LOAD_MARGIN) {
      loadMore();
    }
  }
  function observeSentinel(node: HTMLDivElement): () => void {
    sentinel = node;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) loadMore();
      },
      { root: cardsEl, rootMargin: `${LOAD_MARGIN}px 0px` },
    );
    observer.observe(node);
    return () => {
      observer.disconnect();
      sentinel = null;
    };
  }
  function retryFirstPage(): void {
    firstPageToken += 1;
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
    </form>
  </Panel>

  <section class="flex min-h-0 flex-1 flex-col">
    {#if searchSummary}
      <p class="text-muted mt-1 text-sm leading-6">{searchSummary}</p>
    {/if}
    {#each searchNotes as note, index (index)}
      <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
    {/each}

    {#if firstPageError}
      <Alert variant="error" class="mt-3">
        {firstPageError}
        <Button size="sm" class="ml-2" onclick={retryFirstPage}>{m.search_retry()}</Button>
      </Alert>
    {:else if firstLoading}
      <p class="text-muted mt-3 flex items-center gap-2 text-sm">
        <Spinner />
        {m.search_loading()}
      </p>
    {:else if showEmpty && !showTrueEmpty}
      <p class="text-muted mt-3 text-sm leading-6">{emptyText}</p>
    {/if}

    {#if displayedCards.length > 0}
      <div bind:this={cardsEl} class="mt-3 min-h-0 flex-1 space-y-3 overflow-y-auto">
        {#each displayedCards as card (card.id)}
          <DocumentCard
            {...card}
            labels={buildDocumentCardLabels()}
            {highlightQuery}
            {selectedCategories}
            onCategoryClick={onCardCategoryClick}
            onDomainClick={(d) => {
              domain = domain.trim() === d ? "" : d;
            }}
            selectedDomain={domain}
            showOpenFile={hasLocalCollectedSource(card.externalId, app.config?.sources ?? [])}
            onOpenFile={(id) => app.openCollectedFile(id)}
          />
        {/each}
        <div {@attach observeSentinel} class="mt-4 flex justify-center" aria-live="polite">
          {#if loadMoreTask.isProcessing}
            <span class="text-muted flex items-center gap-2 text-sm"
              ><Spinner /> {m.search_loading()}</span
            >
          {:else if loadMoreError && hasMore}
            <Button onclick={loadMore}>{m.search_retry()}</Button>
          {:else if hasMore && displayedCards.length > 0}
            <Button onclick={loadMore}>{m.search_load_more()}</Button>
          {:else if displayedCards.length > 0}
            <span class="text-muted text-sm">{m.search_no_more_results()}</span>
          {/if}
        </div>
      </div>
    {/if}

    {#if loadMoreError}
      <Alert variant="error" class="mt-3">{loadMoreError}</Alert>
    {/if}
  </section>

  {#if showTrueEmpty}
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
</div>
