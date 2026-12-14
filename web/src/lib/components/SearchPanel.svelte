<script lang="ts">
  import { resolve } from "$app/paths";
  import { Field, IconButton, PagedList, Panel, SegmentedControl } from "mem2-ui";
  import type { PagedCardPage } from "mem2-ui/PagedList.svelte";
  import { createQuery, debounce } from "mem2-ui/task.svelte.js";
  import Blend from "~icons/lucide/blend";
  import Columns2 from "~icons/lucide/columns-2";
  import PowerOff from "~icons/lucide/power-off";
  import Rows2 from "~icons/lucide/rows-2";
  import Sparkles from "~icons/lucide/sparkles";
  import Type from "~icons/lucide/type";
  import X from "~icons/lucide/x";

  import { m } from "#lib/paraglide/messages.js";

  import { failureText, isUnauthorized } from "../api";
  import {
    bulkDeleteDocuments,
    bulkDeleteDocumentsByQuery,
    listCategories,
    listDocuments,
    searchPost,
  } from "../api-client";
  import {
    documentCard,
    hitCard,
    PAGE_SIZE,
    toDocumentCardData,
    webDocumentCardLabels,
  } from "../cards";
  import { CATEGORY_KINDS } from "../consolidation";
  import { formatDateTime } from "../format";
  import { SOURCE_TYPES, type CategoryKind } from "../types";
  import DiscoverPanel from "./DiscoverPanel.svelte";
  let q = $state("");
  /// Icon toggle for the search mode: blend (text + semantic), type (exact
  /// words), sparkles (meaning — the model glyph established in
  /// `policy-icons.ts`). The caption above the control shows the selected
  /// mode's label, mirroring the collector GUI.
  const SEARCH_MODES = [
    { value: "hybrid", label: m.search_mode_hybrid(), icon: Blend },
    { value: "text", label: m.search_mode_text(), icon: Type },
    { value: "semantic", label: m.search_mode_semantic(), icon: Sparkles },
  ] as const;
  type SearchMode = (typeof SEARCH_MODES)[number]["value"];
  let mode = $state<SearchMode>("hybrid");
  /// Discover is one three-state icon toggle — off, below the memory cards,
  /// or beside them — persisted as a single localStorage value. Full-sentence
  /// labels stay the icon buttons' accessible names; `shortLabel` is the
  /// visible caption. A first visit starts off; storage failures (private
  /// mode, quotas) only mean the choice is forgotten on the next visit, never
  /// an error worth showing.
  const DISCOVER_MODES = [
    {
      value: "off",
      label: m.search_discover_off(),
      shortLabel: m.search_discover_off(),
      icon: PowerOff,
    },
    {
      value: "below",
      label: m.search_discover_below(),
      shortLabel: m.search_discover_below_short(),
      icon: Rows2,
    },
    {
      value: "columns",
      label: m.search_discover_columns(),
      shortLabel: m.search_discover_columns_short(),
      icon: Columns2,
    },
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
  let discoverCaption = $derived.by(() => {
    const entry = DISCOVER_MODES.find((e) => e.value === discoverMode);
    return entry?.shortLabel ?? entry?.label ?? m.search_web_results_label();
  });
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
  /// Used labels only (count >= 1), fetched once.
  const categoriesQuery = createQuery({
    execute: (signal: AbortSignal) => listCategories(signal),
    initialValue: { categories: [] },
    deps: (): [] => [],
  });
  let usedCategories = $derived(categoriesQuery.current.categories);
  function countFor(kind: CategoryKind, label: string): number {
    return usedCategories.find((entry) => entry.kind === kind && entry.label === label)?.count ?? 0;
  }
  let listTitle = $derived(searching ? m.search_list_results() : m.search_list_latest());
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
    (signal: AbortSignal, body: SearchBody) => searchPost(body, signal),
    () => 300,
  );
  /// `/documents` takes the same filter fields as `/search`, so the list narrows
  /// even without a query.
  function documentQuery(offset: number) {
    const entries = categoryEntries();
    return {
      limit: PAGE_SIZE,
      offset,
      // `undefined` query props are dropped by the client's serializer.
      source_type: sourceType || undefined,
      domain: domain.trim() || undefined,
      since: since || undefined,
      until: until || undefined,
      category: entries.length ? entries : undefined,
    };
  }
  /// `/documents` is ordered by `seq DESC` in the store, so offset paging walks
  /// from the newest capture backwards.
  async function loadLatestPage(signal: AbortSignal, offset: number): Promise<PagedCardPage> {
    const out = await listDocuments(documentQuery(offset), signal);
    return {
      cards: out.documents.map((doc) => toDocumentCardData(documentCard(doc))),
      count: out.documents.length,
      total: out.total,
      hasMore: out.documents.length === PAGE_SIZE,
    };
  }
  async function loadSearchPage(signal: AbortSignal, offset: number): Promise<PagedCardPage> {
    const body = searchBody(offset);
    const out =
      offset > 0 ? await searchPost(body, signal) : await fetchFirstSearchPage(signal, body);
    const kindLabel = (kind: "both" | "text" | "semantic"): string =>
      kind === "both"
        ? m.search_kind_both()
        : kind === "text"
          ? m.search_kind_text()
          : m.search_kind_semantic();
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
      kinds.length > 1
        ? m.search_summary_breakdown({
            entries: kinds
              .map(([kind, count]) =>
                m.search_summary_breakdown_entry({ count, kind: kindLabel(kind) }),
              )
              .join(" · "),
          })
        : "";
    return {
      cards: out.results.map((hit) => toDocumentCardData(hitCard(hit))),
      count: out.results.length,
      total: out.total,
      hasMore: out.offset + out.results.length < out.total,
      summary: m.search_summary({
        count: out.total,
        breakdown,
        tookMs: out.took_ms,
        degraded: out.degraded ? m.search_summary_degraded() : "",
      }),
      notes: out.notes,
    };
  }
  /// The one loader: hits when there is a query, the newest captures otherwise.
  async function loadPage(signal: AbortSignal, offset: number): Promise<PagedCardPage> {
    return searching ? loadSearchPage(signal, offset) : loadLatestPage(signal, offset);
  }
  /// The current list request as the `query` selection of a bulk delete:
  /// the search text and mode while searching, the filters always. No
  /// `limit`/`offset` — the server resolves the whole matching set, paged
  /// or not.
  function bulkDeleteQuery() {
    const entries = categoryEntries();
    return {
      ...(sourceType ? { source_type: sourceType } : {}),
      ...(domain.trim() ? { domain: domain.trim() } : {}),
      ...(since ? { since } : {}),
      ...(until ? { until } : {}),
      ...(entries.length ? { category: entries } : {}),
      ...(searching ? { q: q.trim(), mode } : {}),
    };
  }
</script>

<Panel>
  <form class="space-y-4">
    <!-- Search field: caption on top; the help text lives in the input's
         placeholder. -->
    <div class="flex flex-wrap items-start gap-2">
      <div class="flex flex-col gap-1.5">
        <span class="text-muted text-[13px]"
          >{SEARCH_MODES.find((entry) => entry.value === mode)?.label ??
            m.search_mode_label()}</span
        >
        <SegmentedControl
          variant="joined"
          ariaLabel={m.search_mode_label()}
          bind:value={mode}
          options={SEARCH_MODES.map((entry) => ({
            value: entry.value,
            label: entry.label,
            icon: entry.icon,
            iconOnly: true,
          }))}
        />
      </div>
      <div class="flex min-w-64 flex-1 flex-col gap-1.5">
        <span class="text-muted text-[13px]">{m.nav_search()}</span>
        <input
          type="search"
          class="field"
          placeholder={m.search_placeholder()}
          aria-label={m.search_input_aria_label()}
          bind:value={q}
        />
      </div>
      <div class="flex flex-col gap-1.5">
        <span class="text-muted text-[13px]">{discoverCaption}</span>
        <SegmentedControl
          variant="joined"
          ariaLabel={m.search_web_results_label()}
          bind:value={() => discoverMode, setDiscoverMode}
          options={DISCOVER_MODES.map((entry) => ({
            value: entry.value,
            label: entry.shortLabel ?? entry.label,
            ariaLabel: entry.label,
            icon: entry.icon,
            iconOnly: true,
          }))}
        />
      </div>
    </div>

    <div class="space-y-8">
      <!-- Filters row: the four fields, then clear at the end; the two
           toggles now flank the search input in the row above. Every cell
           is label on top, control below. All labels share one style, all
           controls share the field height: the `joined`-variant toggles
           (py-2 with a 20px line/icon) match the 38px `.field` input
           beside them. -->
      <div class="flex flex-wrap items-start gap-2">
        <div class="grid min-w-64 flex-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
          <Field label={m.search_source_label()}>
            <select bind:value={sourceType}>
              <option value="">{m.search_source_any()}</option>
              {#each SOURCE_TYPES as source (source)}
                <option value={source}>{source}</option>
              {/each}
            </select>
          </Field>
          <Field label={m.search_domain_label()}>
            <input placeholder="example.org" bind:value={domain} />
          </Field>
          <Field label={m.search_since_label()}>
            <input type="date" bind:value={since} />
          </Field>
          <Field label={m.search_until_label()}>
            <input type="date" bind:value={until} />
          </Field>
        </div>
        <div class="flex flex-col gap-1.5">
          <span class="text-muted text-[13px]">{m.search_clear_label()}</span>
          <div class="flex h-[38px] items-center">
            <IconButton
              size="md"
              title={m.search_clear_all_filters()}
              aria-label={m.search_clear_all_filters()}
              disabled={!filtering}
              onclick={clearFilters}
            >
              <X class="size-5" aria-hidden="true" />
            </IconButton>
          </div>
        </div>
      </div>

      {#if usedCategories.length}
        <div class="flex flex-wrap items-center justify-center gap-x-5 gap-y-1.5">
          {#each CATEGORY_KINDS as def (def.kind)}
            {const used = $derived(
              def.variants
                .map((variant) => ({ variant, count: countFor(def.kind, variant) }))
                .filter((entry) => entry.count > 0),
            )}
            {#if used.length}
              <div class="flex flex-wrap items-center justify-center gap-1.5">
                <span class="text-muted mr-1 text-xs font-medium">{def.label}</span>
                {#each used as entry (entry.variant)}
                  <button
                    type="button"
                    aria-pressed={selectedCategory(def.kind, entry.variant)}
                    onclick={() => toggleCategory(def.kind, entry.variant)}
                    class={`focus-visible:outline-accent cursor-pointer rounded-full border px-2.5 py-1.5 text-xs font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 ${
                      selectedCategory(def.kind, entry.variant)
                        ? "border-accent bg-accent text-canvas font-semibold"
                        : "border-line bg-panel-2 text-ink/85 hover:border-accent/50 hover:text-ink"
                    }`}
                  >
                    {entry.variant}<span class="ml-1 tabular-nums opacity-60">{entry.count}</span>
                  </button>
                {/each}
              </div>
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
    <PagedList
      title={listTitle}
      selectable
      labels={{
        loading: m.list_loading(),
        retry: m.list_retry(),
        loadMore: m.list_load_more(),
        noMoreResults: m.list_no_more_results(),
        selectAll: m.search_select_all(),
        selectAllMatching: m.search_select_all_matching(),
        selectedCount: (count) => m.search_selected_count({ count }),
        selectDocument: (title) => m.search_select_document({ title }),
        actions: m.search_actions(),
        bulkDeleteAction: m.search_bulk_delete_action(),
        bulkDeleteConfirmMessage: (count) => m.search_bulk_delete_confirm_message({ count }),
        bulkDeleteConfirmLabel: m.search_bulk_delete_confirm_label(),
      }}
      cardLabels={webDocumentCardLabels}
      {failureText}
      formatDate={formatDateTime}
      unauthorized={isUnauthorized}
      errorAction={{ href: resolve("/account"), label: m.list_open_account() }}
      onBulkDelete={async (signal, selection) => {
        if (selection.kind === "ids") {
          await bulkDeleteDocuments(selection.ids, signal);
        } else {
          await bulkDeleteDocumentsByQuery(bulkDeleteQuery(), {
            excludeIds: selection.excludeIds,
            signal,
          });
        }
        // Restart the list so deleted cards disappear (its request key
        // changes, which also clears the selection).
        listRefresh += 1;
      }}
      requestKey={requestKey()}
      {loadPage}
      highlightQuery={searching ? q.trim() : ""}
      emptyText={searching
        ? m.search_empty_no_matches()
        : filtering
          ? m.search_empty_no_filter_matches()
          : m.search_empty_no_memories()}
      onCategoryClick={(category) => {
        toggleCategory(category.kind, category.label);
        window.scrollTo({ top: 0, behavior: "smooth" });
      }}
      onDomainClick={(clickedDomain) => {
        domain = domain.trim() === clickedDomain ? "" : clickedDomain;
        window.scrollTo({ top: 0, behavior: "smooth" });
      }}
      {selectedCategories}
      selectedDomain={domain}
    />
  </section>
  <DiscoverPanel query={q} enabled={discoverEnabled} onCaptured={() => (listRefresh += 1)} />
</div>
