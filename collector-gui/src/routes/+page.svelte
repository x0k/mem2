<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import {
    Alert,
    Button,
    createQuery,
    createTask,
    debounce,
    Field,
    IconButton,
    Panel,
    PanelHead,
    SegmentedControl,
    Spinner,
    type FailedTask,
  } from "mem2-ui";
  import X from "~icons/lucide/x";

  import { gotoAddSource } from "../lib/collector/tab";
  import DocumentCard, { type DocumentCardData } from "../lib/DocumentCard.svelte";
  import { getApp } from "../lib/store.svelte";
  import {
    clientListCategories,
    clientListDocuments,
    clientSearch,
    type Category,
    type CategoryKind,
    type DocumentFilters,
    type DocumentSummary,
    type Hit,
  } from "../lib/tauri";

  const app = getApp();
  const PAGE_SIZE = 20;

  const SOURCE_TYPES = ["note", "web", "video", "document", "other"] as const;

  type SearchMode = "hybrid" | "text" | "semantic";
  const SEARCH_MODES: { value: SearchMode; label: string }[] = [
    { value: "hybrid", label: "Best match" },
    { value: "text", label: "Exact words" },
    { value: "semantic", label: "By meaning" },
  ];

  const CATEGORY_KIND_DEFS: { kind: CategoryKind; label: string }[] = [
    { kind: "topic", label: "Topic" },
    { kind: "durability", label: "Durability" },
    { kind: "language", label: "Language" },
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

  function errorMessage(err: unknown): string {
    return err instanceof Error ? err.message : String(err);
  }
  function failureMessage(failure: FailedTask<unknown>): string {
    if (failure.reason === "error") return errorMessage(failure.error);
    if (failure.reason === "timeout") return "The operation timed out — try again.";
    return "The operation was aborted.";
  }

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
  function documentToCard(doc: DocumentSummary): DocumentCardData {
    return {
      id: doc.id,
      title: doc.title,
      snippet: null,
      summary: doc.summary,
      sourceType: doc.source_type,
      domain: doc.domain,
      url: doc.url,
      capturedAt: doc.captured_at,
      categories: doc.categories ?? [],
    };
  }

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
      ...def,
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
      extraPages[key] = [...(extraPages[key] ?? []), page];
      loadMoreError = "";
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
      ? ` · degraded${lastPage.notes.length > 0 ? `: ${lastPage.notes.join("; ")}` : ""}`
      : "";
    const took = typeof lastPage.tookMs === "number" ? ` · took ${lastPage.tookMs} ms` : "";
    return `${lastPage.total} result${lastPage.total === 1 ? "" : "s"}${took}${degradedNote}`;
  });
  const searchNotes = $derived(
    searching && lastPage && !lastPage.degraded ? (lastPage.notes ?? []) : [],
  );
  const emptyText = $derived(
    searching || filtering
      ? "No memories match. Clear the filters or try different words."
      : "No memories yet.",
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
  function retryFirstPage(): void {
    firstPageToken += 1;
  }
</script>

<div class="space-y-4">
  <Panel>
    <form class="space-y-4" onsubmit={(event) => event.preventDefault()}>
      <div class="flex flex-col gap-1.5">
        <span class="text-muted text-[13px]">Search</span>
        <input
          id="client-search"
          type="search"
          class="field text-base"
          placeholder="Search your memories…"
          aria-label="Search memories"
          bind:value={q}
        />
      </div>

      <div class="flex flex-wrap items-start gap-2">
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">Mode</span>
          <SegmentedControl
            variant="field"
            ariaLabel="Search mode"
            bind:value={mode}
            options={SEARCH_MODES.map((entry) => ({
              value: entry.value,
              label: entry.label,
            }))}
          />
        </div>
        <div class="grid min-w-64 flex-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          <Field label="Type">
            <select bind:value={sourceType} aria-label="Type">
              <option value="">Any</option>
              {#each SOURCE_TYPES as source (source)}
                <option value={source}>{source}</option>
              {/each}
            </select>
          </Field>
          <Field label="Domain">
            <input placeholder="example.org" aria-label="Domain" bind:value={domain} />
          </Field>
          <Field label="Captured after">
            <input type="date" aria-label="Captured after" bind:value={since} />
          </Field>
          <Field label="Captured before">
            <input type="date" aria-label="Captured before" bind:value={until} />
          </Field>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">Clear</span>
          <IconButton
            size="md"
            title="Clear filters"
            aria-label="Clear filters"
            disabled={!filtering}
            onclick={clearFilters}
          >
            <X class="size-5" aria-hidden="true" />
          </IconButton>
        </div>
      </div>

      {#if categoryGroups.length > 0}
        <div class="flex flex-col gap-2">
          {#each categoryGroups as group (group.kind)}
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="text-muted mr-1 ml-4 text-xs font-medium first:ml-0">{group.label}</span>
              {#each group.items as entry (`${entry.kind}:${entry.label}`)}
                <button
                  type="button"
                  aria-pressed={categorySelected(entry.kind, entry.label)}
                  onclick={() => toggleCategory(entry.kind, entry.label)}
                  class={`focus-visible:outline-accent cursor-pointer rounded-full border px-2.5 py-1 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 ${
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

  <section aria-labelledby="results-title">
    <PanelHead id="results-title" title={searching ? "Results" : "Latest memories"} />
    {#if searchSummary}
      <p class="text-muted mt-1 text-sm leading-6">{searchSummary}</p>
    {/if}
    {#each searchNotes as note, index (index)}
      <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
    {/each}

    {#if firstPageError}
      <Alert variant="error" class="mt-3">
        {firstPageError}
        <Button size="sm" class="ml-2" onclick={retryFirstPage}>Retry</Button>
      </Alert>
    {:else if firstLoading}
      <p class="text-muted mt-3 flex items-center gap-2 text-sm">
        <Spinner /> Loading…
      </p>
    {:else if showEmpty && !showTrueEmpty}
      <p class="text-muted mt-3 text-sm leading-6">{emptyText}</p>
    {/if}

    {#if displayedCards.length > 0}
      <div class="mt-3 space-y-3">
        {#each displayedCards as card (card.id)}
          <DocumentCard
            {...card}
            {highlightQuery}
            {selectedCategories}
            onCategoryClick={onCardCategoryClick}
          />
        {/each}
      </div>
    {/if}

    {#if loadMoreError}
      <Alert variant="error" class="mt-3">{loadMoreError}</Alert>
    {/if}

    <div class="mt-4 flex justify-start" aria-live="polite">
      {#if loadMoreTask.isProcessing}
        <span class="text-muted flex items-center gap-2 text-sm"><Spinner /> Loading…</span>
      {:else if loadMoreError && hasMore}
        <Button onclick={loadMore}>Retry</Button>
      {:else if hasMore && displayedCards.length > 0}
        <Button onclick={loadMore}>Load more</Button>
      {/if}
    </div>
  </section>

  {#if showTrueEmpty}
    <Panel>
      <p class="text-muted text-sm">
        No memories yet. Add text, drop a file, or connect a source to collect automatically.
      </p>
      <div class="mt-3 flex flex-wrap gap-2">
        <Button variant="primary" onclick={() => void goto(resolve("/capture"))}
          >Capture text</Button
        >
        <Button onclick={() => void goto(resolve("/capture?mode=file"))}>Drop a file</Button>
        <Button onclick={() => gotoAddSource()}>Add a source</Button>
      </div>
    </Panel>
  {/if}
</div>
