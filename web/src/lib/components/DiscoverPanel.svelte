<script lang="ts">
  import { Alert, Badge, Button, PanelHead } from "mem2-ui";

  import { m } from "#lib/paraglide/messages.js";

  import { api, errorText, failureText, jsonInit } from "../api";
  import { ExternalLink } from "../icons";
  import { sourceIcon } from "../source-icons";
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

  // Leading chip mirrors MemoryCard's so the two search columns' text aligns;
  // discovered pages capture as source_type "web".
  const SourceIcon = sourceIcon("web");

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
      return m.discover_results_summary({
        count: discover.results.length,
        tookMs: discover.took_ms,
      });
    }
    if (discovering) return m.discover_searching_web();
    return m.discover_not_saved_hint();
  });

  async function captureDiscovered(result: DiscoverResult): Promise<void> {
    // Each row captures independently and several can be in flight, so this
    // deliberately does not share one task: a task tracks only its latest run.
    const text = (result.content ?? "").trim();
    if (!text) {
      captureStates = {
        ...captureStates,
        [result.url]: { text: m.discover_no_excerpt(), error: true },
      };
      return;
    }
    captureStates = {
      ...captureStates,
      [result.url]: { text: m.capture_capturing(), error: false },
    };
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
    <PanelHead id="discover-results-title" title={m.discover_title()} {description} />
    {#if discoverError}
      <Alert variant="error" class="mt-3">{discoverError}</Alert>
    {/if}
    {#if discover}
      <div class="mt-3 space-y-3">
        {#each discover.results as result (result.url)}
          <article class="card-sm flex gap-3">
            <span
              role="img"
              aria-label="web"
              title="web"
              class="text-muted border-line bg-panel mt-0.5 grid size-9 shrink-0 place-items-center rounded-md border"
            >
              <SourceIcon class="size-4" />
            </span>
            <div class="min-w-0 flex-1">
              <h3 class="text-base leading-snug font-semibold break-words">
                {#if result.url}
                  <a href={result.url} rel="external noreferrer noopener" target="_blank">
                    <Highlight text={result.title || result.url} query={trimmed} />
                  </a>
                {:else}
                  <Highlight text={result.title || m.discover_untitled_result()} query={trimmed} />
                {/if}
              </h3>
              <p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap">
                <Highlight text={(result.content || "").slice(0, 600)} query={trimmed} />
              </p>
              <!-- Footer mirrors MemoryCard's: chips left, actions right. Always
                   rendered (Capture is always there); only the score Badge is conditional. -->
              <div class="border-line/60 mt-3 flex flex-wrap items-center gap-2 border-t pt-2.5">
                {#if result.score !== null}
                  <Badge title={m.discover_relevance_score_title()}
                    >{m.discover_score({ score: result.score.toFixed(3) })}</Badge
                  >
                {/if}
                <span class="ml-auto flex items-center gap-2">
                  {#if captureStates[result.url]}
                    <span
                      class={captureStates[result.url].error
                        ? "text-err text-sm"
                        : "text-ok text-sm"}
                    >
                      {captureStates[result.url].text}
                    </span>
                  {/if}
                  <Button
                    size="sm"
                    disabled={capturing[result.url] ?? false}
                    onclick={() => void captureDiscovered(result)}
                  >
                    {capturing[result.url] ? m.capture_capturing() : m.discover_capture()}
                  </Button>
                </span>
              </div>
            </div>
            {#if result.url}
              <a
                href={result.url}
                rel="external noreferrer noopener"
                target="_blank"
                title={m.common_open_original()}
                aria-label={m.common_open_original()}
                class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
              >
                <ExternalLink aria-hidden="true" class="h-4 w-4" />
              </a>
            {/if}
          </article>
        {/each}
        {#if discover.results.length === 0 && !discovering}
          <p class="text-muted text-sm">{m.discover_no_web_results()}</p>
        {/if}
      </div>
    {:else if discovering}
      <p class="sr-only" aria-live="polite">{m.discover_searching_web()}</p>
    {:else if !discoverError}
      <p class="text-muted mt-3 text-sm">{m.discover_no_web_results()}</p>
    {/if}
  </section>
{/if}
