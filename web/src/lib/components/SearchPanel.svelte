<script lang="ts">
  import { api, jsonInit } from "../api";
  import { documentCard, hitCard, PAGE_SIZE, type CardPage } from "../cards";
  import { debounce } from "../task.svelte";
  import {
    SOURCE_TYPES,
    type DocumentSummary,
    type SearchResponse,
    type TagCount,
    type TagMode,
  } from "../types";
  import Button from "./Button.svelte";
  import PagedList from "./PagedList.svelte";
  import Panel from "./Panel.svelte";
  import SectionHeader from "./SectionHeader.svelte";
  import TagFilter from "./TagFilter.svelte";

  interface Props {
    tags?: TagCount[];
  }

  let { tags: knownTags = [] }: Props = $props();

  let q = $state("");
  let mode = $state("hybrid");
  let sourceType = $state("");
  let domain = $state("");
  let since = $state("");
  let until = $state("");
  let selectedTags = $state<string[]>([]);
  let tagMode = $state<TagMode>("any");

  let searching = $derived(q.trim() !== "");
  let filtering = $derived(
    Boolean(sourceType || domain.trim() || since || until || selectedTags.length),
  );

  /// Resets the filter fields but keeps the query, so the same search can be
  /// widened without retyping it.
  function clearFilters(): void {
    sourceType = "";
    domain = "";
    since = "";
    until = "";
    selectedTags = [];
    tagMode = "any";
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
    tags?: string[];
    tag_mode?: TagMode;
  }

  /// One cursor, one list: the key decides which source the list pages through.
  function requestKey(): string {
    const filters = [sourceType, domain.trim(), since, until, selectedTags.join(","), tagMode];
    return searching
      ? JSON.stringify(["search", q.trim(), mode, ...filters])
      : JSON.stringify(["latest", ...filters]);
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
    if (selectedTags.length > 0) {
      body.tags = selectedTags;
      body.tag_mode = tagMode;
    }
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
    if (selectedTags.length > 0) {
      // A query string cannot repeat `tags`; the server splits commas.
      params.push(["tags", selectedTags.join(",")]);
      params.push(["tag_mode", tagMode]);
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
    const matches = out.total === 1 ? "match" : "matches";
    return {
      cards: out.results.map(hitCard),
      count: out.results.length,
      hasMore: out.offset + out.results.length < out.total,
      summary: `${out.total} ${matches} · ${out.mode} · ${out.took_ms} ms${out.degraded ? " · degraded" : ""}`,
      notes: out.notes,
    };
  }

  /// The one loader: hits when there is a query, the newest captures otherwise.
  async function loadPage(signal: AbortSignal, offset: number): Promise<CardPage> {
    return searching ? loadSearchPage(signal, offset) : loadLatestPage(signal, offset);
  }
</script>

<Panel title="Search" description="Find a memory by exact words, meaning, or both.">
  <form class="space-y-3">
    <div class="flex flex-wrap gap-2">
      <input
        type="search"
        class="field min-w-52 flex-1"
        placeholder="What you remember…"
        aria-label="Search memories"
        bind:value={q}
      />
      <select class="field-sm self-stretch" aria-label="Search mode" bind:value={mode}>
        <option value="hybrid">hybrid</option>
        <option value="text">text</option>
        <option value="semantic">semantic</option>
      </select>
    </div>

    <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
      <label class="text-muted space-y-1 text-xs">
        <span>Source</span>
        <select class="field-sm w-full" bind:value={sourceType}>
          <option value="">any</option>
          {#each SOURCE_TYPES as source (source)}
            <option value={source}>{source}</option>
          {/each}
        </select>
      </label>
      <label class="text-muted space-y-1 text-xs">
        <span>Domain</span>
        <input class="field-sm w-full" placeholder="example.org" bind:value={domain} />
      </label>
      <label class="text-muted space-y-1 text-xs">
        <span>Since</span>
        <input class="field-sm w-full" type="date" bind:value={since} />
      </label>
      <label class="text-muted space-y-1 text-xs">
        <span>Until</span>
        <input class="field-sm w-full" type="date" bind:value={until} />
      </label>
    </div>

    <TagFilter tags={knownTags} bind:selected={selectedTags} bind:mode={tagMode} />

    {#if filtering}
      <div class="flex justify-end">
        <Button size="sm" variant="ghost" onclick={clearFilters}>Clear filters</Button>
      </div>
    {/if}
  </form>
</Panel>

<section aria-labelledby="memory-list-title">
  <SectionHeader id="memory-list-title" title={listTitle} description={listDescription} />
  <PagedList
    requestKey={requestKey()}
    {loadPage}
    highlightQuery={searching ? q.trim() : ""}
    emptyText={searching
      ? "No memories matched."
      : filtering
        ? "No memories match these filters."
        : "No memories yet. Capture a page and it will appear here."}
  />
</section>
