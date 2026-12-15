<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { Button, Panel, SearchPanel } from "mem2-ui";
  import type { PagedCardPage } from "mem2-ui/PagedList.svelte";
  import type { SearchRequest } from "mem2-ui/SearchPanel.svelte";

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
  import { errorMessage, failureMessage, getApp } from "#lib/store.svelte";
  import {
    clientBulkDocuments,
    clientCreateDocument,
    clientDiscover,
    clientListCategories,
    clientListDocuments,
    clientSearch,
    SOURCE_TYPES,
  } from "#lib/tauri";

  const app = getApp();
  const PAGE_SIZE = 20;

  // Everything transport- or copy-specific about search lives here; the
  // shared mem2-ui SearchPanel owns the form state, request derivation,
  // debounce, discover toggle/layout and the paged list wiring. The Tauri
  // wrappers take no AbortSignal — the panel's query discards stale
  // answers instead. Connection readiness gates the panel via `enabled`.
  async function loadPage(
    _signal: AbortSignal,
    request: SearchRequest,
    offset: number,
  ): Promise<PagedCardPage> {
    if (request.searching) {
      const out = await clientSearch({
        q: request.q,
        mode: request.mode,
        limit: PAGE_SIZE,
        offset,
        ...request.filters,
      });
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
    const out = await clientListDocuments({ limit: PAGE_SIZE, offset, ...request.filters });
    return {
      cards: out.documents.map(documentToCard),
      count: out.documents.length,
      total: out.total,
      hasMore: out.documents.length === PAGE_SIZE,
      notes: [],
    };
  }
</script>

<div class="absolute inset-0 flex min-h-0 flex-col gap-3">
  <SearchPanel
    enabled={app.connectionReady}
    fillHeight
    categoriesTimeoutMs={120_000}
    labels={{
      modeLabel: m.search_mode_aria_label(),
      modeHybrid: m.search_mode_best_match(),
      modeText: m.search_mode_exact_words(),
      modeSemantic: m.search_mode_by_meaning(),
      searchLabel: m.search_label(),
      searchPlaceholder: m.search_placeholder(),
      searchInputAriaLabel: m.search_input_aria_label(),
      sourceLabel: m.search_type_label(),
      sourceAny: m.search_type_any(),
      domainLabel: m.search_domain_label(),
      sinceLabel: m.search_captured_after_label(),
      untilLabel: m.search_captured_before_label(),
      clearLabel: m.search_clear_label(),
      clearFilters: m.search_clear_filters(),
      webResultsLabel: m.search_web_results_label(),
      discoverOff: m.search_discover_off(),
      discoverBelow: m.search_discover_below(),
      discoverBelowShort: m.search_discover_below_short(),
      discoverColumns: m.search_discover_columns(),
      discoverColumnsShort: m.search_discover_columns_short(),
      categoriesLoadFailed: m.search_categories_load_failed(),
      retry: m.search_retry(),
    }}
    listLabels={{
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
    {loadPage}
    listCategories={async () => clientListCategories()}
    categoryKinds={["topic", "durability", "language"]}
    {categoryKindLabel}
    sourceTypes={SOURCE_TYPES.map((source) => ({
      value: source.value,
      label: sourceTypeLabel(source.value),
    }))}
    onBulkDelete={async (_signal, selection, request) => {
      if (selection.kind === "ids") {
        await clientBulkDocuments({ operation: "delete", ids: selection.ids });
      } else {
        // The current request as the `query` selection: the search text
        // and mode while searching, the filters always.
        await clientBulkDocuments({
          operation: "delete",
          query: request.searching
            ? { q: request.q, mode: request.mode, ...request.filters }
            : { ...request.filters },
          exclude_ids: selection.excludeIds,
        });
      }
    }}
    failureText={failureMessage}
    errorText={errorMessage}
    discover={async (body) => clientDiscover(body)}
    captureResult={(payload) => clientCreateDocument(payload)}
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
    onOpenFileForCard={(card) =>
      hasLocalCollectedSource(card.externalId, app.config?.sources ?? [])
        ? (id) => app.openCollectedFile(id)
        : undefined}
  >
    {#snippet emptyState(state)}
      {#if state.enabled}
        {#if state.searching || state.filtering}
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
  </SearchPanel>
</div>
