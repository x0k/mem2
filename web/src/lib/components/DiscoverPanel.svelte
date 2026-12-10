<script lang="ts">
  import { Alert, Badge, Button, PanelHead } from "mem2-ui";

  import { api, errorText, failureText, jsonInit } from "../api";
  import { createQuery, debounce } from "../task.svelte";
  import type { DiscoverResponse, DiscoverResult } from "../types";
  import Highlight from "./Highlight.svelte";

  interface Props {
    /// The search box's query: discover runs for the same words as memory search.
    query: string;
    /// Opt-in and off by default. While false no web search runs and nothing renders.
    enabled: boolean;
    onCaptured?: () => void;
  }
  let { query, enabled, onCaptured }: Props = $props();

  let trimmed = $derived(query.trim());
  let captureStates = $state<Record<string, { text: string; error: boolean }>>({});
  let capturing = $state<Record<string, boolean>>({});
  // Debounced like the memory search's first page, but longer: this is a remote
  // web-search call, so every pause in typing should not fire one. Aborting the
  // previous run cancels the pending call (see `debounce` in task.svelte.ts).
  const fetchDiscover = debounce(
    (signal: AbortSignal, q: string) =>
      api<DiscoverResponse>("/discover", {
        ...jsonInit("POST", { query: q, max_results: 5 }),
        signal,
      }),
    () => 600,
  );
  const discoverQuery = createQuery({
    execute: (signal: AbortSignal, on: boolean, q: string) =>
      on && q ? fetchDiscover(signal, q) : Promise.resolve(null),
    // The server allows the proxy 20s (MEM2_DISCOVER_TIMEOUT_SECS); the 8s task
    // default would cut slow web searches off before they answered.
    timeoutMs: 25_000,
    initialValue: null as DiscoverResponse | null,
    deps: (): [boolean, string] => [enabled, trimmed],
  });
  /// Previous results stay on screen while a new query is in flight; they are
  /// replaced only when the new search answers, as in the paged memory list.
  let discover = $derived(discoverQuery.current);
  let discovering = $derived(discoverQuery.isProcessing);
  let discoverError = $derived.by(() => {
    const failure = discoverQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureText(failure);
  });
  let description = $derived.by(() => {
    if (discover) {
      const count = discover.results.length;
      return `${count} ${count === 1 ? "result" : "results"} · ${discover.took_ms} ms · not saved`;
    }
    if (discovering) return "Searching the web…";
    return "Web results are not saved until you capture one.";
  });

  async function captureDiscovered(result: DiscoverResult): Promise<void> {
    // Each row captures independently and several can be in flight, so this
    // deliberately does not share one task: a task tracks only its latest run.
    const text = (result.content ?? "").trim();
    if (!text) {
      captureStates = {
        ...captureStates,
        [result.url]: { text: "This result has no excerpt to capture.", error: true },
      };
      return;
    }
    captureStates = { ...captureStates, [result.url]: { text: "Capturing…", error: false } };
    capturing = { ...capturing, [result.url]: true };
    const payload: Record<string, string> = { body: text, source_type: "web" };
    if (result.title) payload.title = result.title;
    if (result.url) payload.url = result.url;
    try {
      const out = await api<{ status: string; id: string }>(
        "/documents",
        jsonInit("POST", payload),
      );
      captureStates = {
        ...captureStates,
        [result.url]: { text: `${out.status}: ${out.id}`, error: false },
      };
      onCaptured?.();
    } catch (problem) {
      captureStates = {
        ...captureStates,
        [result.url]: { text: errorText(problem), error: true },
      };
    } finally {
      capturing = { ...capturing, [result.url]: false };
    }
  }
</script>

{#if enabled && trimmed}
  <section aria-labelledby="discover-results-title">
    <PanelHead id="discover-results-title" title="Discover" {description} />
    {#if discoverError}
      <Alert variant="error" class="mt-3">{discoverError}</Alert>
    {/if}
    {#if discover}
      <div class="mt-3 space-y-3">
        {#each discover.results as result (result.url)}
          <article class="card-sm">
            <h3 class="text-sm font-semibold break-words">
              {#if result.url}
                <a href={result.url} rel="external noreferrer noopener" target="_blank">
                  <Highlight text={result.title || result.url} query={trimmed} />
                </a>
              {:else}
                <Highlight text={result.title || "Untitled result"} query={trimmed} />
              {/if}
            </h3>
            {#if result.score !== null}
              <div class="mt-1"><Badge>score {result.score.toFixed(3)}</Badge></div>
            {/if}
            <p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap">
              <Highlight text={(result.content || "").slice(0, 600)} query={trimmed} />
            </p>
            <div class="mt-3 flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                disabled={capturing[result.url] ?? false}
                onclick={() => void captureDiscovered(result)}
              >
                {capturing[result.url] ? "Capturing…" : "Capture"}
              </Button>
              {#if captureStates[result.url]}
                <span
                  class={captureStates[result.url].error ? "text-err text-sm" : "text-ok text-sm"}
                >
                  {captureStates[result.url].text}
                </span>
              {/if}
            </div>
          </article>
        {/each}
        {#if discover.results.length === 0 && !discovering}
          <p class="text-muted text-sm">No web results.</p>
        {/if}
      </div>
    {:else if discovering}
      <p class="sr-only" aria-live="polite">Searching the web…</p>
    {:else if !discoverError}
      <p class="text-muted mt-3 text-sm">No web results.</p>
    {/if}
  </section>
{/if}
