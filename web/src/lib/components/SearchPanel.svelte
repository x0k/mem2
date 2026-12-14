<script lang="ts">
  import { resolve } from "$app/paths";
  import { SearchPanel } from "mem2-ui";
  import type { PagedCardPage } from "mem2-ui/PagedList.svelte";
  import type { SearchRequest } from "mem2-ui/SearchPanel.svelte";

  import { m } from "#lib/paraglide/messages.js";

  import { errorText, failureText, isUnauthorized } from "../api";
  import {
    bulkDeleteDocuments,
    bulkDeleteDocumentsByQuery,
    createDocument,
    discover as discoverWeb,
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
  import { SOURCE_TYPES } from "../types";

  // Everything transport- or copy-specific about search lives here; the
  // shared mem2-ui SearchPanel owns the form state, request derivation,
  // debounce, discover toggle/layout and the paged list wiring.
  async function loadPage(
    signal: AbortSignal,
    request: SearchRequest,
    offset: number,
  ): Promise<PagedCardPage> {
    if (!request.searching) {
      // `/documents` takes the same filter fields as `/search`, so the list
      // narrows even without a query. It is ordered by `seq DESC` in the
      // store, so offset paging walks from the newest capture backwards.
      const out = await listDocuments({ limit: PAGE_SIZE, offset, ...request.filters }, signal);
      return {
        cards: out.documents.map((doc) => toDocumentCardData(documentCard(doc))),
        count: out.documents.length,
        total: out.total,
        hasMore: out.documents.length === PAGE_SIZE,
      };
    }
    const out = await searchPost(
      { q: request.q, mode: request.mode, limit: PAGE_SIZE, offset, ...request.filters },
      signal,
    );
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
</script>

<SearchPanel
  labels={{
    modeLabel: m.search_mode_label(),
    modeHybrid: m.search_mode_hybrid(),
    modeText: m.search_mode_text(),
    modeSemantic: m.search_mode_semantic(),
    searchLabel: m.nav_search(),
    searchPlaceholder: m.search_placeholder(),
    searchInputAriaLabel: m.search_input_aria_label(),
    sourceLabel: m.search_source_label(),
    sourceAny: m.search_source_any(),
    domainLabel: m.search_domain_label(),
    sinceLabel: m.search_since_label(),
    untilLabel: m.search_until_label(),
    clearLabel: m.search_clear_label(),
    clearFilters: m.search_clear_all_filters(),
    webResultsLabel: m.search_web_results_label(),
    discoverOff: m.search_discover_off(),
    discoverBelow: m.search_discover_below(),
    discoverBelowShort: m.search_discover_below_short(),
    discoverColumns: m.search_discover_columns(),
    discoverColumnsShort: m.search_discover_columns_short(),
    resultsTitle: m.search_list_results(),
    latestTitle: m.search_list_latest(),
  }}
  listLabels={{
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
  {loadPage}
  {listCategories}
  categoryKinds={CATEGORY_KINDS.map((def) => def.kind)}
  categoryKindLabel={(kind) => CATEGORY_KINDS.find((def) => def.kind === kind)?.label ?? kind}
  sourceTypes={SOURCE_TYPES.map((source) => ({ value: source, label: source }))}
  onBulkDelete={async (signal, selection, request) => {
    if (selection.kind === "ids") {
      await bulkDeleteDocuments(selection.ids, signal);
    } else {
      // The current list request as the `query` selection: the search text
      // and mode while searching, the filters always. No `limit`/`offset`
      // — the server resolves the whole matching set, paged or not.
      await bulkDeleteDocumentsByQuery(
        {
          ...(request.searching ? { q: request.q, mode: request.mode } : {}),
          ...request.filters,
        },
        { excludeIds: selection.excludeIds, signal },
      );
    }
  }}
  {failureText}
  {errorText}
  discover={async (body, signal) => {
    const out = await discoverWeb(body, signal);
    return { results: out.results, tookMs: out.took_ms };
  }}
  captureResult={(payload) => createDocument(payload)}
  discoverLabels={{
    title: m.discover_title(),
    searchingWeb: m.discover_searching_web(),
    notSavedHint: m.discover_not_saved_hint(),
    noResults: m.discover_no_web_results(),
    untitledResult: m.discover_untitled_result(),
    noExcerpt: m.discover_no_excerpt(),
    capture: m.discover_capture(),
    capturing: m.capture_capturing(),
    relevanceScoreTitle: m.discover_relevance_score_title(),
    score: (score) => m.discover_score({ score }),
    resultsSummary: (count, tookMs) => m.discover_results_summary({ count, tookMs }),
    openOriginal: m.common_open_original(),
  }}
  formatDate={formatDateTime}
  unauthorized={isUnauthorized}
  errorAction={{ href: resolve("/account"), label: m.list_open_account() }}
  afterChipToggle={() => window.scrollTo({ top: 0, behavior: "smooth" })}
>
  {#snippet emptyState(state)}
    <p class="text-muted mt-1 text-sm leading-6">
      {state.searching
        ? m.search_empty_no_matches()
        : state.filtering
          ? m.search_empty_no_filter_matches()
          : m.search_empty_no_memories()}
    </p>
  {/snippet}
</SearchPanel>
