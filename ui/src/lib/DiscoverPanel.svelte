<script lang="ts" module>
  /**
   * One web result from the public discover endpoint, in the shape the
   * panel renders. Hosts map their wire type (`took_ms` stays on the
   * wire; `tookMs` here) onto this and hand the panel a `discover`
   * function — the web app's generated client, the desktop GUI's Tauri
   * proxy, or a test fake.
   */
  export interface DiscoverResultData {
    title?: string | null;
    url?: string;
    content?: string;
    score?: number | null;
  }

  export interface DiscoverResponseData {
    results: DiscoverResultData[];
    tookMs: number;
  }

  /**
   * What capturing one web result sends. The panel builds it from the
   * result alone (the excerpt verbatim, as a `web` source), so hosts
   * only supply the transport: the web app posts it to the internal
   * create route (which derives the identity server-side), the GUI to
   * `/api/v1/documents` (whose Tauri proxy derives it client-side).
   */
  export interface DiscoverCapturePayload {
    body: string;
    source_type: "web";
    title?: string | null;
    url: string;
  }

  /** The capture outcome the panel reports back per result. */
  export interface DiscoverCaptureOutcome {
    status: string;
    id: string;
  }

  /** Host-localized copy for everything the panel renders itself. */
  export interface DiscoverLabels {
    title: string;
    searchingWeb: string;
    notSavedHint: string;
    noResults: string;
    untitledResult: string;
    noExcerpt: string;
    capture: string;
    capturing: string;
    relevanceScoreTitle: string;
    score: (score: string) => string;
    resultsSummary: (count: number, tookMs: number) => string;
    openOriginal: string;
  }
</script>

<script lang="ts">
  import ExternalLink from "~icons/lucide/external-link";

  import Alert from "./Alert.svelte";
  import Badge from "./Badge.svelte";
  import Button from "./Button.svelte";
  import Highlight from "./Highlight.svelte";
  import PanelHead from "./PanelHead.svelte";
  import { sourceIcon } from "./source-icons";
  import { createQuery, debounce, type FailedTask } from "./task.svelte.js";

  interface Props {
    /// The search box's query: discover runs for the same words as memory
    /// search. Visibility is the parent's decision — mount this panel only
    /// while a web search should be on screen (toggle on, query present);
    /// the panel itself always renders its chrome and never searches for
    /// an empty query.
    query: string;
    /// Host-localized copy for the panel's own chrome.
    labels: DiscoverLabels;
    /// One web-search call against the public discover endpoint. The
    /// signal aborts the pending debounce and superseded calls; a
    /// transport that cannot abort (the GUI's Tauri invoke) may ignore
    /// it — the query discards stale answers either way.
    discover: (
      body: { query: string; max_results: number },
      signal: AbortSignal,
    ) => Promise<DiscoverResponseData>;
    /// Captures one result's excerpt as a new memory.
    captureResult: (payload: DiscoverCapturePayload) => Promise<DiscoverCaptureOutcome>;
    /// Formats a failed web-search query for display.
    failureText: (failure: FailedTask<unknown>) => string;
    /// Formats a failed capture for display.
    errorText: (error: unknown) => string;
    /// Called after a result is captured (hosts refresh their memory list).
    onCaptured: () => void;
  }
  let { query, labels, discover, captureResult, failureText, errorText, onCaptured }: Props =
    $props();

  // Leading chip mirrors MemoryCard's so the two search columns' text aligns;
  // discovered pages capture as source_type "web".
  const SourceIcon = sourceIcon("web");

  let trimmed = $derived(query.trim());
  let captureStates = $state<Record<string, { text: string; error: boolean }>>({});
  let capturing = $state<Record<string, boolean>>({});
  // Debounced like the memory search's first page, but longer: this is a remote
  // web-search call, so every pause in typing should not fire one. Aborting the
  // previous run cancels the pending call (see `debounce` in task.svelte.js).
  const fetchDiscover = debounce(
    (signal: AbortSignal, q: string) => discover({ query: q, max_results: 5 }, signal),
    () => 600,
  );
  const discoverQuery = createQuery({
    execute: (signal: AbortSignal, q: string) =>
      q ? fetchDiscover(signal, q) : Promise.resolve(null),
    // The server allows the proxy 20s (MEM2_DISCOVER_TIMEOUT_SECS); the 8s task
    // default would cut slow web searches off before they answered.
    timeoutMs: 25_000,
    initialValue: null as DiscoverResponseData | null,
    deps: (): [string] => [trimmed],
  });
  /// Previous results stay on screen while a new query is in flight; they are
  /// replaced only when the new search answers, as in the paged memory list.
  let discoverResponse = $derived(discoverQuery.current);
  let discovering = $derived(discoverQuery.isProcessing);
  let discoverError = $derived.by(() => {
    const failure = discoverQuery.error;
    if (!failure || failure.reason === "aborted") return "";
    return failureText(failure);
  });
  let description = $derived.by(() => {
    if (discoverResponse) {
      return labels.resultsSummary(discoverResponse.results.length, discoverResponse.tookMs);
    }
    if (discovering) return labels.searchingWeb;
    return labels.notSavedHint;
  });

  async function captureDiscovered(result: DiscoverResultData): Promise<void> {
    const url = result.url ?? "";
    // Each row captures independently and several can be in flight, so this
    // deliberately does not share one task: a task tracks only its latest run.
    const text = (result.content ?? "").trim();
    if (!text) {
      captureStates = {
        ...captureStates,
        [url]: { text: labels.noExcerpt, error: true },
      };
      return;
    }
    captureStates = {
      ...captureStates,
      [url]: { text: labels.capturing, error: false },
    };
    capturing = { ...capturing, [url]: true };
    const payload: DiscoverCapturePayload = {
      body: text,
      source_type: "web",
      title: result.title,
      url,
    };
    try {
      const out = await captureResult(payload);
      captureStates = {
        ...captureStates,
        [url]: { text: `${out.status}: ${out.id}`, error: false },
      };
      onCaptured();
    } catch (problem) {
      captureStates = {
        ...captureStates,
        [url]: { text: errorText(problem), error: true },
      };
    } finally {
      capturing = { ...capturing, [url]: false };
    }
  }
</script>

<section aria-labelledby="discover-results-title">
  <PanelHead id="discover-results-title" title={labels.title} {description} />
  {#if discoverError}
    <Alert variant="error" class="mt-3">{discoverError}</Alert>
  {/if}
  {#if trimmed}
    {#if discoverResponse}
      <div class="mt-3 space-y-3">
        {#each discoverResponse.results as result, index (`${result.url ?? ""}-${index}`)}
          {@const url = result.url ?? ""}
          <article class="border-line bg-panel-2/50 flex gap-3 rounded-lg border p-3">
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
                {#if url}
                  <a href={url} rel="external noreferrer noopener" target="_blank">
                    <Highlight text={result.title || url} query={trimmed} />
                  </a>
                {:else}
                  <Highlight text={result.title || labels.untitledResult} query={trimmed} />
                {/if}
              </h3>
              <p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap">
                <Highlight text={(result.content || "").slice(0, 600)} query={trimmed} />
              </p>
              <!-- Footer mirrors MemoryCard's: chips left, actions right. Always
                   rendered (Capture is always there); only the score Badge is conditional. -->
              <div class="border-line/60 mt-3 flex flex-wrap items-center gap-2 border-t pt-2.5">
                {#if result.score !== null && result.score !== undefined}
                  <Badge title={labels.relevanceScoreTitle}
                    >{labels.score(result.score.toFixed(3))}</Badge
                  >
                {/if}
                <span class="ml-auto flex items-center gap-2">
                  {#if captureStates[url]}
                    <span class={captureStates[url].error ? "text-err text-sm" : "text-ok text-sm"}>
                      {captureStates[url].text}
                    </span>
                  {/if}
                  <Button
                    size="sm"
                    disabled={capturing[url] ?? false}
                    onclick={() => void captureDiscovered(result)}
                  >
                    {capturing[url] ? labels.capturing : labels.capture}
                  </Button>
                </span>
              </div>
            </div>
            {#if url}
              <a
                href={url}
                rel="external noreferrer noopener"
                target="_blank"
                title={labels.openOriginal}
                aria-label={labels.openOriginal}
                class="text-muted hover:text-accent hover:bg-panel-2 relative z-10 self-start rounded-md p-1.5 transition-colors hover:no-underline"
              >
                <ExternalLink aria-hidden="true" class="h-4 w-4" />
              </a>
            {/if}
          </article>
        {/each}
        {#if discoverResponse.results.length === 0 && !discovering}
          <p class="text-muted text-sm">{labels.noResults}</p>
        {/if}
      </div>
    {:else if discovering}
      <p class="sr-only" aria-live="polite">{labels.searchingWeb}</p>
    {:else if !discoverError}
      <p class="text-muted mt-3 text-sm">{labels.noResults}</p>
    {/if}
  {/if}
</section>
