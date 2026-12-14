<script lang="ts" module>
  import type {
    DocumentCardData,
    DocumentCardCategory,
    DocumentCardLabels,
  } from "./DocumentCard.svelte";

  /** One page of a paged card list, as a host loader returns it. */
  export interface PagedCardPage {
    cards: DocumentCardData[];
    /** Rows returned before de-duplication, so the cursor always advances. */
    count: number;
    /** Documents matching the request before paging (search and list both report it). */
    total: number;
    hasMore: boolean;
    /** Host-formatted summary line, when the source provides one. */
    summary?: string;
    /** Host-formatted notes (e.g. degraded-search explanations). */
    notes?: string[];
  }

  /** Host-localized copy for everything the list renders itself. */
  export interface PagedListLabels {
    loading: string;
    retry: string;
    loadMore: string;
    noMoreResults: string;
    selectAll: string;
    selectAllMatching: string;
    selectedCount: (count: number) => string;
    selectDocument: (title: string) => string;
    actions: string;
    bulkDeleteAction: string;
    bulkDeleteConfirmMessage: (count: number) => string;
    bulkDeleteConfirmLabel: string;
  }

  /// What a bulk delete applies to, as captured from the selection: an
  /// explicit id list, or every document matching the list's current
  /// request except `excludeIds` (individually deselected after
  /// select-all). The host resolves the matching kind from its live
  /// query/filters, so matches never paged into this list are included.
  export type BulkDeleteSelection =
    | { kind: "ids"; ids: string[] }
    | { kind: "matching"; excludeIds: string[] };

  export type { DocumentCardData, DocumentCardCategory, DocumentCardLabels };
</script>

<script lang="ts">
  import { tick, type Snippet } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import ChevronDown from "~icons/lucide/chevron-down";

  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Checkbox from "./Checkbox.svelte";
  import { askConfirm } from "./confirm.svelte.js";
  import DocumentCard from "./DocumentCard.svelte";
  import PanelHead from "./PanelHead.svelte";
  import { createQuery, createTask, type FailedTask } from "./task.svelte.js";

  interface Props {
    /// Identity of the request behind the list: a change restarts it at page 0.
    requestKey: string;
    /// Loads one page starting at `offset` rows into the result.
    loadPage: (signal: AbortSignal, offset: number) => Promise<PagedCardPage>;
    /// Host-localized copy for the list's own chrome.
    labels: PagedListLabels;
    /// Host-localized copy for each card's chrome.
    cardLabels: DocumentCardLabels;
    /// Formats a failed page load / delete for display.
    failureText: (failure: FailedTask<unknown>) => string;
    /// Shown when a loaded list is empty (unless `emptyState` is given).
    emptyText?: string;
    /// Rendered instead of `emptyText` when a loaded list is empty.
    emptyState?: Snippet;
    /// Terms to mark in titles and snippets, usually the current search query.
    highlightQuery?: string;
    /// Applies a category filter when a category chip is clicked.
    onCategoryClick?: (category: DocumentCardCategory) => void;
    /// Applies a domain filter when a domain chip is clicked.
    onDomainClick?: (domain: string) => void;
    /// Categories currently active in the filters; a matching chip renders selected.
    selectedCategories?: DocumentCardCategory[];
    /// Domain currently in the Domain filter; a matching domain chip renders selected.
    selectedDomain?: string;
    /// Heading above the list; with `selectable`, the selection toolbar
    /// (count + select-all + actions dropdown) takes its place.
    title?: string;
    /// Enable the selection mode (checkboxes, card-click toggling) and the
    /// mass-action toolbar.
    selectable?: boolean;
    /// Deletes the captured selection; resolving means done (the host
    /// refreshes the list via `requestKey`). When absent, select-all falls
    /// back to the loaded results only.
    onBulkDelete?: (signal: AbortSignal, selection: BulkDeleteSelection) => Promise<void>;
    /// Card date formatter passthrough (defaults to the shared one).
    formatDate?: (value: string | null | undefined) => string;
    /// Per-card local-file action, when the host can resolve the card's
    /// document to a local file. Absent (or returning undefined) renders
    /// no file button on that card.
    onOpenFileForCard?: (card: DocumentCardData) => ((externalId: string) => void) | undefined;
    /// Recognizes an authorization failure in a page-load error, for
    /// showing `errorAction` next to it.
    unauthorized?: (error: unknown) => boolean;
    /// Link shown next to an authorization page-load error.
    errorAction?: { href: string; label: string };
    /// Scroll container the sentinel observes (defaults to the viewport
    /// when the host's page itself scrolls).
    scrollRoot?: () => Element | null;
  }
  let {
    requestKey,
    loadPage,
    labels,
    cardLabels,
    failureText,
    emptyText = "",
    emptyState,
    highlightQuery = "",
    onCategoryClick,
    onDomainClick,
    selectedCategories = [],
    selectedDomain = "",
    title = "",
    selectable = false,
    onBulkDelete,
    formatDate,
    onOpenFileForCard,
    unauthorized,
    errorAction,
    scrollRoot,
  }: Props = $props();
  /// How close the sentinel gets to the viewport before the next page starts.
  const LOAD_MARGIN = 400;
  interface LoadedPage {
    offset: number;
    page: PagedCardPage;
  }
  const emptyPage: LoadedPage = {
    offset: 0,
    page: { cards: [], count: 0, total: 0, hasMore: true },
  };
  // Const binding, mutated in place (`length = 0` + push on a new first
  // page, push on appends): `$state` proxy reactivity does the rest.
  const items = $state<DocumentCardData[]>([]);
  // Mass-action selection by document id (search hits can repeat a
  // document per chunk; toggling one selects them all), in one set whose
  // meaning flips with `selectAllMatching`: normally the selected ids;
  // in server-side select-all mode, the excluded ids (everything the
  // current request matches except these, resolved by the server at
  // delete time). Cleared when the request changes (see the requestKey
  // effect below). `matchingTotal` is the matching count before
  // exclusions, carried by every page; it numbers the toolbar and the
  // confirmation dialog with no counting call of its own. It is page
  // state, not selection state: clearing the selection keeps it (so
  // select-all → deselect-all → select-all still numbers correctly),
  // and only a request change resets it until the new first page lands.
  const selectionIds = new SvelteSet<string>();
  let selectAllMatching = $state(false);
  let matchingTotal = $state(0);
  // Bumped whenever the selection is cleared, so a delete prepared against
  // a superseded selection is abandoned instead of applied to the new one.
  let selectionEpoch = 0;
  let deleteError = $state("");
  // The whole delete flow (count, confirm, execute) is a task: the
  // default `waitPrevious` combinator replaces the manual in-flight
  // guard, and success/failure land in the callbacks. `execute` reports
  // whether it actually deleted (false on cancel/zero/stale), so
  // `onSuccess` only clears the selection for a delete that happened.
  // The timeout is raised from the 8s default to cover resolving +
  // deleting a whole query — and the confirmation dialog's think time,
  // which runs inside the task.
  const deleteTask = createTask({
    execute: async (signal: AbortSignal, plan: DeletePlan) => {
      const count = await plan.count(signal);
      if (count === 0 || plan.stale()) return false;
      const confirmed = await askConfirm(labels.bulkDeleteConfirmMessage(count), {
        confirmLabel: labels.bulkDeleteConfirmLabel,
        danger: true,
      });
      if (!confirmed || plan.stale()) return false;
      // A matching selection re-resolves server-side now, so the count
      // above is the pages' `total` snapshot, while the deletion itself
      // covers the query as it stands.
      await plan.execute(signal);
      return true;
    },
    onSuccess: (applied, plan) => {
      if (applied && !plan.stale()) clearSelection();
    },
    onFailure: (failure, plan) => {
      if (!plan.stale()) deleteError = failureText(failure);
    },
    timeoutMs: 300_000,
  });
  let deleting = $derived(deleteTask.isProcessing);
  // Document ids currently loaded, de-duplicated: search hits can repeat
  // a document per chunk, and selection is by document. Maintained
  // incrementally alongside `items` in onSuccess (below) instead of being
  // re-derived from the whole list on every appended page; it also
  // dedupes appended pages, since a row shifted between pages repeats
  // its document (hits are fused one-per-document, list rows unique).
  const loadedIds = new SvelteSet<string>();

  function isSelected(id: string): boolean {
    return selectAllMatching ? !selectionIds.has(id) : selectionIds.has(id);
  }

  function clearSelection(): void {
    selectionIds.clear();
    selectAllMatching = false;
    selectionEpoch += 1;
  }

  function toggleSelect(id: string, selected: boolean): void {
    // In matching mode the set holds exclusions, so the update inverts.
    if (selectAllMatching ? !selected : selected) selectionIds.add(id);
    else selectionIds.delete(id);
  }

  function toggleSelectAll(selected: boolean): void {
    if (!selected) {
      clearSelection();
      return;
    }
    if (onBulkDelete) {
      // One clear serves both readings: previous explicit selections are
      // superseded, and re-checking while already matching drops the
      // exclusions. The count is already known: every page carries the
      // matching `total` (see onSuccess), so selecting all matching needs
      // no counting call before it can number the toolbar.
      selectionIds.clear();
      selectAllMatching = true;
      return;
    }
    selectionIds.clear();
    for (const id of loadedIds) selectionIds.add(id);
  }

  // Explicit-mode header state, reading `selectionIds` as selections
  // (in matching mode the header derives from the exclusions instead).
  const allLoadedSelected = $derived.by(() => {
    if (loadedIds.size === 0) return false;
    for (const id of loadedIds) if (!selectionIds.has(id)) return false;
    return true;
  });
  const someLoadedSelected = $derived.by(() => {
    for (const id of loadedIds) if (selectionIds.has(id)) return true;
    return false;
  });
  const headerChecked = $derived(selectAllMatching ? selectionIds.size === 0 : allLoadedSelected);
  const headerIndeterminate = $derived(
    selectAllMatching ? selectionIds.size > 0 : someLoadedSelected && !allLoadedSelected,
  );
  const matchingSelectedCount = $derived(Math.max(0, matchingTotal - selectionIds.size));
  const selectedCount = $derived(selectAllMatching ? matchingSelectedCount : selectionIds.size);
  // Selection mode is derived, not a toggle: it is active exactly while
  // something is selected. Cards show checkboxes only then; clicking a
  // card still toggles the first selection into existence, and clearing
  // the last one hides them again.
  const hasSelection = $derived(selectedCount > 0);
  // A new request (query or filters changed) invalidates the selection
  // immediately, not only when its first page lands: the host builds the
  // by-query body from live state, so a stale query-mode selection must
  // not survive into the next request's window.
  let lastRequestKey: string | null = null;
  $effect(() => {
    if (lastRequestKey === null) {
      lastRequestKey = requestKey;
      return;
    }
    if (requestKey !== lastRequestKey) {
      lastRequestKey = requestKey;
      clearSelection();
      // The previous request's total is stale from here until its first
      // page replaces it (onSuccess) — unlike a mere selection clear,
      // which keeps it for a same-request re-select.
      matchingTotal = 0;
    }
  });
  let actionsOpen = $state(false);
  let toolbarEl = $state<HTMLDivElement | null>(null);
  $effect(() => {
    if (!actionsOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (toolbarEl && !toolbarEl.contains(event.target as Node)) actionsOpen = false;
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") actionsOpen = false;
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  });

  /// A delete captured before any await: how to count it (for the
  /// confirmation), how to execute it, and whether the selection it was
  /// captured from has since been superseded. Explicit ids are
  /// self-contained, so they never go stale; a matching selection is
  /// re-resolved by the host from its live query at execute time, so it
  /// is only valid while the selection epoch and mode are unchanged.
  interface DeletePlan {
    count: (signal: AbortSignal) => Promise<number>;
    execute: (signal: AbortSignal) => Promise<void>;
    stale: () => boolean;
  }

  function deletePlan(): DeletePlan | null {
    if (!onBulkDelete) return null;
    const deleteBulk = onBulkDelete;
    if (selectAllMatching) {
      const excludeIds = [...selectionIds];
      const epoch = selectionEpoch;
      return {
        // Numbered by the pages' own `total` minus the exclusions captured
        // above (read synchronously at execute start, before any await).
        count: async () => matchingSelectedCount,
        execute: (signal: AbortSignal) => deleteBulk(signal, { kind: "matching", excludeIds }),
        stale: () => epoch !== selectionEpoch || !selectAllMatching,
      };
    }
    if (selectionIds.size === 0) return null;
    const ids = [...selectionIds];
    return {
      count: async () => ids.length,
      execute: (signal: AbortSignal) => deleteBulk(signal, { kind: "ids", ids }),
      stale: () => false,
    };
  }

  /// Captures the plan and hands the whole flow to `deleteTask`; the
  /// task's `waitPrevious` combinator ignores launches while one is
  /// already in flight.
  function deleteSelected(): void {
    const plan = deletePlan();
    if (!plan) return;
    deleteError = "";
    deleteTask.run(plan);
  }
  let summary = $state("");
  let notes = $state<string[]>([]);
  let hasMore = $state(true);
  let sentinel: HTMLDivElement | null = null;
  /// Incremented to request the next page; the query's deps turn it into a run.
  let pageToken = $state(0);
  /// Plain state: `execute` and `onSuccess` read and advance the cursor without
  /// making the deps effect re-run on every page.
  let activeKey = "";
  let nextOffset = 0;
  const pageQuery = createQuery({
    execute: async (signal: AbortSignal, runKey: string, _token: number) => {
      // A new request key starts at zero; the same key continues from the cursor.
      const offset = runKey === activeKey ? nextOffset : 0;
      return { offset, page: await loadPage(signal, offset) };
    },
    initialValue: emptyPage,
    deps: (): [string, number] => [requestKey, pageToken],
    onSuccess: ({ offset, page }, runKey) => {
      if (runKey !== activeKey) {
        clearSelection();
        deleteError = "";
      }
      let grew = page.cards.length;
      if (offset === 0) {
        items.length = 0;
        items.push(...page.cards);
        loadedIds.clear();
        for (const card of page.cards) {
          loadedIds.add(card.id);
        }
      } else {
        // Rows can shift between pages, so skip anything already on screen.
        const fresh: DocumentCardData[] = [];
        for (const card of page.cards) {
          if (loadedIds.has(card.id)) continue;
          loadedIds.add(card.id);
          fresh.push(card);
        }
        grew = fresh.length;
        items.push(...fresh);
      }
      activeKey = runKey;
      nextOffset = offset + page.count;
      // Every page carries the full matching total; keep the latest as the
      // pre-exclusion count for a matching selection.
      matchingTotal = page.total;
      hasMore = page.hasMore;
      summary = page.summary ?? "";
      notes = page.notes ?? [];
      // A page of only duplicates adds no height, so topping the viewport up
      // again would not move the sentinel.
      if (grew > 0) void fillViewport();
    },
  });
  let pageError = $derived.by(() => {
    const failure = pageQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureText(failure);
  });
  let pageAuthError = $derived(
    pageQuery.error?.reason === "error" && unauthorized?.(pageQuery.error.error) === true,
  );
  let showEmpty = $derived(
    items.length === 0 &&
      !pageQuery.isFailed &&
      !pageQuery.isProcessing &&
      (emptyText !== "" || emptyState !== undefined),
  );
  function loadMore(): void {
    if (pageQuery.isProcessing) return;
    // A failed page keeps its cursor, so the same call retries it.
    if (!hasMore && !pageQuery.isFailed) return;
    pageToken += 1;
  }
  /// A short page on a tall screen leaves the sentinel in view, where no
  /// new intersection is reported. Top the viewport up explicitly.
  async function fillViewport(): Promise<void> {
    await tick();
    if (!sentinel || !hasMore || pageQuery.isProcessing) return;
    const root = scrollRoot?.();
    const limit = root ? root.getBoundingClientRect().bottom : window.innerHeight;
    if (sentinel.getBoundingClientRect().top <= limit + LOAD_MARGIN) {
      loadMore();
    }
  }
  function observeSentinel(node: HTMLDivElement): () => void {
    sentinel = node;
    // Defer to after mount so a host-provided scroll root (bound on a
    // wrapper element around this list) has been assigned its ref.
    let observer: IntersectionObserver | undefined;
    let cancelled = false;
    void tick().then(() => {
      if (cancelled || !sentinel) return;
      observer = new IntersectionObserver(
        (entries) => {
          if (entries.some((entry) => entry.isIntersecting)) loadMore();
        },
        { root: scrollRoot?.() ?? null, rootMargin: `${LOAD_MARGIN}px 0px` },
      );
      observer.observe(node);
    });
    return () => {
      cancelled = true;
      observer?.disconnect();
      sentinel = null;
    };
  }
</script>

{#if selectable}
  <div bind:this={toolbarEl} class="mt-1 flex items-center justify-between gap-2">
    <label class={["flex items-center gap-2", loadedIds.size > 0 && !deleting && "cursor-pointer"]}>
      <Checkbox
        size="sm"
        checked={headerChecked}
        indeterminate={headerIndeterminate}
        onchange={(value) => toggleSelectAll(value)}
        disabled={deleting || loadedIds.size === 0}
        ariaLabel={onBulkDelete ? labels.selectAllMatching : labels.selectAll}
        title={onBulkDelete ? labels.selectAllMatching : labels.selectAll}
      />
      <span id="memory-list-title" class="text-sm font-medium">
        {labels.selectedCount(selectedCount)}
      </span>
    </label>
    <div class="relative">
      <Button
        variant="secondary"
        size="sm"
        disabled={deleting || !hasSelection}
        aria-haspopup="menu"
        aria-expanded={actionsOpen}
        onclick={() => (actionsOpen = !actionsOpen)}
      >
        {labels.actions}<ChevronDown class="size-4" aria-hidden="true" />
      </Button>
      {#if actionsOpen}
        <div
          role="menu"
          class="border-line bg-panel absolute right-0 z-20 mt-1 min-w-44 rounded-md border p-1 shadow-lg"
        >
          <button
            type="button"
            role="menuitem"
            class="text-err hover:bg-panel-2 flex w-full cursor-pointer items-center rounded px-2 py-1.5 text-left text-sm"
            onclick={() => {
              actionsOpen = false;
              deleteSelected();
            }}
          >
            {labels.bulkDeleteAction}
          </button>
        </div>
      {/if}
    </div>
  </div>
{:else if title}
  <PanelHead id="memory-list-title" {title} />
{/if}
{#if deleteError}
  <Alert variant="error" class="mt-3">{deleteError}</Alert>
{/if}
{#if pageError}
  <Alert variant="error" class="mt-3">
    {pageError}
    {#if pageAuthError && errorAction}
      · <a href={errorAction.href}>{errorAction.label}</a>
    {/if}
  </Alert>
{/if}
{#if summary}
  <!-- Deliberately mirrors PanelHead's description spacing (mt-1, leading-6) so
       the Results and Discover columns align when shown side by side. -->
  <p class="text-muted mt-1 text-sm leading-6">{summary}</p>
{/if}
{#each notes as note, index (index)}
  <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
{/each}
{#if items.length === 0}
  {#if pageQuery.status === "idle" || pageQuery.isProcessing}
    <p class="text-muted mt-1 text-sm leading-6">{labels.loading}</p>
  {:else if showEmpty}
    {#if emptyState}
      {@render emptyState()}
    {:else}
      <p class="text-muted mt-1 text-sm leading-6">{emptyText}</p>
    {/if}
  {/if}
{:else}
  <div class="mt-3 space-y-3">
    {#each items as card (card.id)}
      <DocumentCard
        {...card}
        labels={cardLabels}
        {formatDate}
        {highlightQuery}
        {onCategoryClick}
        {onDomainClick}
        {selectedCategories}
        {selectedDomain}
        selectionMode={hasSelection}
        selected={isSelected(card.id)}
        onToggleSelect={selectable ? toggleSelect : undefined}
        selectLabel={labels.selectDocument(card.title ?? card.url ?? card.id)}
        onOpenFile={onOpenFileForCard?.(card)}
      />
    {/each}
  </div>
{/if}
<div {@attach observeSentinel} class="mt-4 flex justify-center">
  {#if pageQuery.isProcessing && items.length > 0}
    <span class="text-muted text-sm" aria-live="polite">{labels.loading}</span>
  {:else if pageQuery.isFailed}
    <Button onclick={loadMore}>{labels.retry}</Button>
  {:else if hasMore && items.length > 0}
    <Button onclick={loadMore}>{labels.loadMore}</Button>
  {:else if items.length > 0}
    <span class="text-muted text-sm">{labels.noMoreResults}</span>
  {/if}
</div>
