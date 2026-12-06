<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";

  import { api, failureText, isUnauthorized, jsonInit } from "../api";
  import { createQuery, debounce } from "../task.svelte";
  import type { SearchResponse, TagCount } from "../types";
  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";
  import TagChips from "./TagChips.svelte";

  interface Props {
    tags?: TagCount[];
  }

  let { tags = [] }: Props = $props();

  let q = $state("");
  let mode = $state("hybrid");
  let sourceType = $state("");
  let domain = $state("");
  let since = $state("");
  let until = $state("");
  let tag = $state("");

  /// The body of `POST /search`. A body keeps the query out of the URL, browser
  /// history and any reverse-proxy access log.
  interface SearchBody {
    q: string;
    mode: string;
    source_type?: string;
    domain?: string;
    since?: string;
    until?: string;
    tag?: string;
  }

  function searchBody(query: string): SearchBody {
    const body: SearchBody = { q: query, mode };
    for (const [key, value] of [
      ["source_type", sourceType],
      ["domain", domain.trim()],
      ["since", since],
      ["until", until],
      ["tag", tag],
    ] as const) {
      if (value) body[key] = value;
    }
    return body;
  }

  const runSearch = debounce(
    (signal: AbortSignal, body: SearchBody) =>
      api<SearchResponse>("/search", { ...jsonInit("POST", body), signal }),
    () => 300,
  );

  // `deps` re-runs the query when the text, mode, or any filter changes. An
  // empty query resolves to null instead of hitting the API.
  const searchQuery = createQuery({
    execute: (signal: AbortSignal, body: SearchBody) =>
      body.q ? runSearch(signal, body) : Promise.resolve(null),
    initialValue: null as SearchResponse | null,
    deps: (): [SearchBody] => [searchBody(q.trim())],
  });

  let results = $derived(
    searchQuery.error && searchQuery.error.reason !== "aborted" ? null : searchQuery.current,
  );
  let actionError = $derived.by(() => {
    const failure = searchQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureText(failure);
  });
  let authError = $derived.by(() => {
    const failure = searchQuery.error;
    if (failure?.reason !== "error") return false;
    return isUnauthorized(failure.error);
  });
  let searching = $derived(searchQuery.isProcessing);
  let summary = $derived.by(() => {
    if (!results) return "";
    const matches = results.total === 1 ? "match" : "matches";
    return `${results.total} ${matches} · ${results.mode} · ${results.took_ms} ms`;
  });
</script>

<Panel
  title="Search"
  description="Find a memory by exact words, meaning, or both. Results update as you type; filters are optional."
>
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
      {#if searching}
        <span class="text-muted self-center text-sm" aria-live="polite">Searching…</span>
      {/if}
    </div>

    <div class="grid gap-2 sm:grid-cols-2 lg:grid-cols-5">
      <label class="text-muted space-y-1 text-xs">
        <span>Source</span>
        <select class="field-sm w-full" bind:value={sourceType}>
          <option value="">any</option>
          <option value="note">note</option>
          <option value="web">web</option>
          <option value="video">video</option>
          <option value="document">document</option>
          <option value="other">other</option>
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
      <label class="text-muted space-y-1 text-xs">
        <span>Tag</span>
        <select class="field-sm w-full" bind:value={tag}>
          <option value="">any</option>
          {#each tags as item (item.kind + ":" + item.label)}
            <option value={item.label}>{item.kind}: {item.label} ({item.count})</option>
          {/each}
        </select>
      </label>
    </div>
  </form>

  {#if actionError}
    <div class="mt-3">
      <Alert variant="error">
        {actionError}
        {#if authError}
          · <a href={resolve("/account")}>Open Account</a>
        {/if}
      </Alert>
    </div>
  {/if}

  {#if results}
    <p class="text-muted mt-4 text-sm">
      {summary}
      {#if results.degraded}<span class="text-warn"> · degraded</span>{/if}
    </p>
    {#each results.notes as note, index (index)}
      <p class="border-accent/40 text-muted mt-2 border-l-2 pl-3 text-sm">{note}</p>
    {/each}

    {#if results.results.length === 0}
      <p class="text-muted mt-3 text-sm">No memories matched.</p>
    {:else}
      <div class="mt-3 space-y-3">
        {#each results.results as hit (hit.document_id + ":" + hit.seq)}
          <article class="border-line bg-panel-2/50 rounded-lg border p-3">
            <h3 class="text-sm font-semibold break-words">
              {#if hit.url}
                <a href={hit.url} rel="external noreferrer noopener" target="_blank">
                  {hit.title || hit.url}
                </a>
              {:else}
                {hit.title || hit.document_id}
              {/if}
            </h3>

            <div class="text-muted mt-2 flex flex-wrap items-center gap-1.5 text-xs">
              <span class="border-line rounded-full border px-2 py-0.5">{hit.matched}</span>
              <span class="border-line rounded-full border px-2 py-0.5">{hit.source_type}</span>
              <TagChips tags={hit.tags} />
              {#if hit.domain}
                <span class="border-line rounded-full border px-2 py-0.5">{hit.domain}</span>
              {/if}
              <span>{hit.captured_at}</span>
              {#if hit.chunk_ordinal !== null}
                <span>· chunk {hit.chunk_ordinal}</span>
              {/if}
              {#if hit.distance !== null}
                <span>· d={hit.distance.toFixed(3)}</span>
              {/if}
            </div>

            <p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap">{hit.snippet}</p>

            <div class="mt-3">
              <Button
                size="sm"
                onclick={() => void goto(resolve("/document/[id]", { id: hit.document_id }))}
              >
                Open memory
              </Button>
            </div>
          </article>
        {/each}
      </div>
    {/if}
  {/if}
</Panel>
