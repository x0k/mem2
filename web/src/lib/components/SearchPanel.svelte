<script lang="ts">
  import { Field, IconButton, Panel, PanelHead } from "mem2-ui";
  import { onMount } from "svelte";
  import Blend from "~icons/lucide/blend";
  import Columns2 from "~icons/lucide/columns-2";
  import Power from "~icons/lucide/power";
  import Rows2 from "~icons/lucide/rows-2";
  import Sparkles from "~icons/lucide/sparkles";
  import Type from "~icons/lucide/type";
  import X from "~icons/lucide/x";

  import { api, jsonInit } from "../api";
  import { documentCard, hitCard, PAGE_SIZE, type CardPage } from "../cards";
  import { CATEGORY_KINDS } from "../consolidation";
  import { createQuery, debounce } from "../task.svelte";
  import {
    SOURCE_TYPES,
    type CategoryCount,
    type CategoryKind,
    type DocumentSummary,
    type SearchResponse,
  } from "../types";
  import DiscoverPanel from "./DiscoverPanel.svelte";
  import PagedList from "./PagedList.svelte";
  let q = $state("");
  let mode = $state("hybrid");
  /// Icon toggle for the search mode: blend (text + semantic), type (exact
  /// words), sparkles (meaning — the model glyph established in
  /// `policy-icons.ts`). Labels live in `title`/`aria-label` only.
  const SEARCH_MODES = [
    { value: "hybrid", label: "Hybrid search", icon: Blend },
    { value: "text", label: "Text search", icon: Type },
    { value: "semantic", label: "Semantic search", icon: Sparkles },
  ] as const;
  /// Discover is one three-state icon toggle — off, below the memory cards,
  /// or beside them — persisted as a single localStorage value. A first visit
  /// starts off; storage failures (private mode, quotas) only mean the choice
  /// is forgotten on the next visit, never an error worth showing.
  const DISCOVER_MODES = [
    { value: "off", label: "No web results", icon: Power },
    { value: "below", label: "Show web results below", icon: Rows2 },
    { value: "columns", label: "Show web results in two columns", icon: Columns2 },
  ] as const;
  type DiscoverMode = (typeof DISCOVER_MODES)[number]["value"];
  const DISCOVER_KEY = "mem2.discover.mode";
  function storedMode(): DiscoverMode {
    try {
      const value = localStorage.getItem(DISCOVER_KEY);
      return DISCOVER_MODES.some((entry) => entry.value === value)
        ? (value as DiscoverMode)
        : "off";
    } catch {
      return "off";
    }
  }
  let discoverMode = $state<DiscoverMode>(storedMode());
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
  /// Bumped when a web result is captured, so the memory list restarts and the
  /// new document appears without a reload.
  let listRefresh = $state(0);
  let sourceType = $state("");
  let domain = $state("");
  let since = $state("");
  let until = $state("");
  let categories = $state<Partial<Record<CategoryKind, string[]>>>({});
  /// Active category filters as `{kind, label}` pairs, for highlighting card chips.
  let selectedCategories = $derived(
    CATEGORY_KINDS.flatMap((def) =>
      (categories[def.kind] ?? []).map((label) => ({ kind: def.kind, label })),
    ),
  );
  let searching = $derived(q.trim() !== "");
  let filtering = $derived(
    Boolean(sourceType || domain.trim() || since || until || categoryEntries().length > 0),
  );
  /// Resets the filter fields but keeps the query, so the same search can be
  /// widened without retyping it.
  function clearFilters(): void {
    sourceType = "";
    domain = "";
    since = "";
    until = "";
    categories = {};
  }
  function selectedCategory(kind: CategoryKind, label: string): boolean {
    return (categories[kind] ?? []).includes(label);
  }
  function toggleCategory(kind: CategoryKind, label: string): void {
    const current = categories[kind] ?? [];
    if (current.includes(label)) {
      const nextLabels = current.filter((entry) => entry !== label);
      if (nextLabels.length === 0) {
        const next = { ...categories };
        delete next[kind];
        categories = next;
      } else {
        categories = { ...categories, [kind]: nextLabels };
      }
    } else {
      categories = { ...categories, [kind]: [...current, label] };
    }
  }
  function categoryEntries(): string[] {
    const entries: string[] = [];
    for (const def of CATEGORY_KINDS) {
      const selected = new Set(categories[def.kind] ?? []);
      for (const variant of def.variants) {
        if (selected.has(variant)) entries.push(`${def.kind}:${variant}`);
      }
    }
    return entries;
  }
  /// Used labels only (count >= 1), fetched once; `deps` omitted, so `run` is manual.
  const categoriesQuery = createQuery({
    execute: (signal: AbortSignal) =>
      api<{ categories: CategoryCount[] }>("/categories", { signal }),
    initialValue: { categories: [] },
  });
  onMount(() => {
    categoriesQuery.run();
  });
  let usedCategories = $derived(categoriesQuery.current.categories);
  function countFor(kind: CategoryKind, label: string): number {
    return usedCategories.find((entry) => entry.kind === kind && entry.label === label)?.count ?? 0;
  }
  let listTitle = $derived(searching ? "Results" : "Latest");
  let listDescription = $derived.by(() => {
    if (searching) return "Matches, best first. Loads more as you scroll.";
    if (filtering) return "Newest matches for your filters. Loads more as you scroll.";
    return "Everything you captured, newest first. Loads more as you scroll.";
  });
  interface SearchBody {
    q: string;
    mode: string;
    limit: number;
    offset: number;
    source_type?: string;
    domain?: string;
    since?: string;
    until?: string;
    category?: string[];
  }
  /// One cursor, one list: the key decides which source the list pages through.
  function requestKey(): string {
    const filters = [sourceType, domain.trim(), since, until, ...categoryEntries()];
    return searching
      ? JSON.stringify(["search", q.trim(), mode, listRefresh, ...filters])
      : JSON.stringify(["latest", listRefresh, ...filters]);
  }
  function searchBody(offset: number): SearchBody {
    const body: SearchBody = { q: q.trim(), mode, limit: PAGE_SIZE, offset };
    for (const [key, value] of [
      ["source_type", sourceType],
      ["domain", domain.trim()],
      ["since", since],
      ["until", until],
    ] as const) {
      if (value) body[key] = value;
    }
    const entries = categoryEntries();
    if (entries.length) body.category = entries;
    return body;
  }
  /// Debounce covers typing, where the first page replaces the list. Later pages
  /// are explicit requests (scroll or button), so they go out immediately.
  const fetchFirstSearchPage = debounce(
    (signal: AbortSignal, body: SearchBody) =>
      api<SearchResponse>("/search", { ...jsonInit("POST", body), signal }),
    () => 300,
  );
  /// `/documents` takes the same filter fields as `/search`, so the list narrows
  /// even without a query. Built by hand rather than with `URLSearchParams` to keep
  /// this a plain request URL, not reactive component state.
  function documentQuery(offset: number): string {
    const params: Array<[string, string]> = [
      ["limit", String(PAGE_SIZE)],
      ["offset", String(offset)],
    ];
    for (const [key, value] of Object.entries({
      source_type: sourceType,
      domain: domain.trim(),
      since,
      until,
    })) {
      if (value) params.push([key, value]);
    }
    for (const entry of categoryEntries()) {
      params.push(["category", entry]);
    }
    return params.map(([key, value]) => `${key}=${encodeURIComponent(value)}`).join("&");
  }
  /// `/documents` is ordered by `seq DESC` in the store, so offset paging walks
  /// from the newest capture backwards.
  async function loadLatestPage(signal: AbortSignal, offset: number): Promise<CardPage> {
    const out = await api<{ documents: DocumentSummary[] }>(`/documents?${documentQuery(offset)}`, {
      signal,
    });
    return {
      cards: out.documents.map(documentCard),
      count: out.documents.length,
      hasMore: out.documents.length === PAGE_SIZE,
    };
  }
  async function loadSearchPage(signal: AbortSignal, offset: number): Promise<CardPage> {
    const body = searchBody(offset);
    const out =
      offset > 0
        ? await api<SearchResponse>("/search", { ...jsonInit("POST", body), signal })
        : await fetchFirstSearchPage(signal, body);
    const matches = out.total === 1 ? "hit" : "hits";
    // Per-kind split over the whole answer set, but only when more than one
    // kind is present — in text/semantic mode it would just repeat the total.
    const kinds = (
      [
        ["both", out.counts?.both ?? 0],
        ["text", out.counts?.text ?? 0],
        ["semantic", out.counts?.semantic ?? 0],
      ] as const
    ).filter(([, count]) => count > 0);
    const breakdown =
      kinds.length > 1 ? ` (${kinds.map(([kind, count]) => `${count} ${kind}`).join(" · ")})` : "";
    return {
      cards: out.results.map(hitCard),
      count: out.results.length,
      hasMore: out.offset + out.results.length < out.total,
      summary: `${out.total} ${matches}${breakdown} · ${out.took_ms} ms${out.degraded ? " · degraded" : ""}`,
      notes: out.notes,
    };
  }
  /// The one loader: hits when there is a query, the newest captures otherwise.
  async function loadPage(signal: AbortSignal, offset: number): Promise<CardPage> {
    return searching ? loadSearchPage(signal, offset) : loadLatestPage(signal, offset);
  }
</script>

<Panel>
  <form class="space-y-4">
    <!-- Search field: caption on top; the help text lives in the input's
         placeholder. -->
    <div class="flex flex-col gap-1.5">
      <span class="text-muted text-[13px]">Search</span>
      <input
        type="search"
        class="field"
        placeholder="Find a memory by exact words, meaning, or both. Optionally also search the web for the same words."
        aria-label="Search memories"
        bind:value={q}
      />
    </div>

    <div class="space-y-8">
      <!-- Filters row: the two toggles together at the start, then the four
         fields, then clear at the end. Every cell is label on top, control
         below. All labels share
         one style, all controls share the field height (py-2 with a
         20px line/icon). -->
      <div class="flex flex-wrap items-start gap-2">
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">Search mode</span>
          <div class="flex" role="group" aria-label="Search mode">
            {#each SEARCH_MODES as entry (entry.value)}
              {const ModeIcon = $derived(entry.icon)}
              <button
                type="button"
                title={entry.label}
                aria-label={entry.label}
                aria-pressed={mode === entry.value}
                onclick={() => (mode = entry.value)}
                class={`grid w-10 cursor-pointer place-items-center border-y border-r py-2 text-sm transition-colors first:rounded-l-md first:border-l last:rounded-r-md ${
                  mode === entry.value
                    ? "border-line bg-panel-2 text-ink font-semibold"
                    : "border-line bg-canvas text-muted hover:text-ink"
                }`}
              >
                <ModeIcon class="size-5" stroke-width="2.5" aria-hidden="true" />
              </button>
            {/each}
          </div>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">Web results</span>
          <div class="flex" role="group" aria-label="Web results">
            {#each DISCOVER_MODES as entry (entry.value)}
              {const ModeIcon = $derived(entry.icon)}
              <button
                type="button"
                title={entry.label}
                aria-label={entry.label}
                aria-pressed={discoverMode === entry.value}
                onclick={() => setDiscoverMode(entry.value)}
                class={`grid w-10 cursor-pointer place-items-center border-y border-r py-2 text-sm transition-colors first:rounded-l-md first:border-l last:rounded-r-md ${
                  discoverMode === entry.value
                    ? "border-line bg-panel-2 text-ink font-semibold"
                    : "border-line bg-canvas text-muted hover:text-ink"
                }`}
              >
                <ModeIcon class="size-5" aria-hidden="true" />
              </button>
            {/each}
          </div>
        </div>
        <div class="grid min-w-64 flex-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          <Field label="Source">
            <select bind:value={sourceType}>
              <option value="">any</option>
              {#each SOURCE_TYPES as source (source)}
                <option value={source}>{source}</option>
              {/each}
            </select>
          </Field>
          <Field label="Domain">
            <input placeholder="example.org" bind:value={domain} />
          </Field>
          <Field label="Since">
            <input type="date" bind:value={since} />
          </Field>
          <Field label="Until">
            <input type="date" bind:value={until} />
          </Field>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">Clear</span>
          <IconButton
            size="md"
            title="Clear all filters"
            aria-label="Clear all filters"
            disabled={!filtering}
            onclick={clearFilters}
          >
            <X class="size-5" aria-hidden="true" />
          </IconButton>
        </div>
      </div>

      {#if usedCategories.length}
        <div class="flex flex-wrap items-center gap-1.5">
          {#each CATEGORY_KINDS as def (def.kind)}
            {const used = $derived(
              def.variants
                .map((variant) => ({ variant, count: countFor(def.kind, variant) }))
                .filter((entry) => entry.count > 0),
            )}
            {#if used.length}
              <span
                class="text-muted mr-1 ml-4 text-xs font-semibold tracking-wide uppercase first:ml-0"
                >{def.label}</span
              >
              {#each used as entry (entry.variant)}
                <button
                  type="button"
                  aria-pressed={selectedCategory(def.kind, entry.variant)}
                  onclick={() => toggleCategory(def.kind, entry.variant)}
                  class={`cursor-pointer rounded-full border px-2.5 py-1 text-xs font-medium transition-colors ${
                    selectedCategory(def.kind, entry.variant)
                      ? "border-accent bg-accent text-canvas font-semibold"
                      : "border-line bg-panel-2 text-ink/85 hover:border-accent/50 hover:text-ink"
                  }`}
                >
                  {entry.variant}<span class="ml-1 tabular-nums opacity-60">{entry.count}</span>
                </button>
              {/each}
            {/if}
          {/each}
        </div>
      {/if}
    </div>
  </form>
</Panel>
<!-- One results row whose class alone picks the layout, so toggling it does
     not remount (and refetch) either list. Stacked: web results below the
     memory cards. Two columns: beside them — but only once a query exists,
     since DiscoverPanel renders nothing without one; before that the memory
     list keeps the full width instead of sitting in a half-empty grid. -->
<div
  class={discoverEnabled && twoColumns && searching
    ? "grid items-start gap-6 lg:grid-cols-2"
    : "space-y-4"}
>
  <section aria-labelledby="memory-list-title">
    <PanelHead id="memory-list-title" title={listTitle} description={listDescription} />
    <PagedList
      requestKey={requestKey()}
      {loadPage}
      highlightQuery={searching ? q.trim() : ""}
      emptyText={searching
        ? "No memories matched."
        : filtering
          ? "No memories match these filters."
          : "No memories yet. Capture a page and it will appear here."}
      onCategoryClick={(category) => {
        toggleCategory(category.kind, category.label);
        window.scrollTo({ top: 0, behavior: "smooth" });
      }}
      onDomainClick={(clickedDomain) => {
        domain = clickedDomain;
        window.scrollTo({ top: 0, behavior: "smooth" });
      }}
      {selectedCategories}
      selectedDomain={domain}
    />
  </section>
  <DiscoverPanel query={q} enabled={discoverEnabled} onCaptured={() => (listRefresh += 1)} />
</div>
