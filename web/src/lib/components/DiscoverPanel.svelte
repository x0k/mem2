<script lang="ts">
  import { api, errorText, failureText, jsonInit } from "../api";
  import { abortPrevious, createTask } from "../task.svelte";
  import type { DiscoverResponse, DiscoverResult } from "../types";
  import Alert from "./Alert.svelte";
  import Badge from "./Badge.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";
  import SectionHeader from "./SectionHeader.svelte";

  interface Props {
    onCaptured?: () => void;
  }

  let { onCaptured }: Props = $props();

  let query = $state("");
  let discover = $state<DiscoverResponse | null>(null);
  let error = $state("");
  let captureStates = $state<Record<string, { text: string; error: boolean }>>({});
  let capturing = $state<Record<string, boolean>>({});

  const discoverTask = createTask({
    execute: (signal: AbortSignal, query: string) =>
      api<DiscoverResponse>("/discover", {
        ...jsonInit("POST", { query, max_results: 5 }),
        signal,
      }),
    combinator: abortPrevious,
    onSuccess: (data) => {
      discover = data;
      error = "";
    },
    onFailure: (failure) => {
      discover = null;
      error = failureText(failure);
    },
  });

  let discovering = $derived(discoverTask.isProcessing);

  function runDiscover(event?: SubmitEvent): void {
    event?.preventDefault();
    if (!query.trim()) {
      error = "Type something to discover.";
      return;
    }
    discoverTask.run(query.trim());
  }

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

<Panel title="Discover" description="Search the web. Results are not saved until you capture one.">
  <form onsubmit={runDiscover} class="flex flex-wrap gap-2">
    <input
      type="search"
      class="field min-w-52 flex-1"
      placeholder="Search the web…"
      aria-label="Discover on the web"
      bind:value={query}
    />
    <Button type="submit" disabled={discovering}>
      {discovering ? "Searching…" : "Discover"}
    </Button>
  </form>

  {#if error}
    <Alert variant="error" class="mt-3">{error}</Alert>
  {/if}
</Panel>

{#if discover}
  <section aria-labelledby="discover-results-title">
    <SectionHeader
      id="discover-results-title"
      title="Results"
      description={`${discover.results.length} ${
        discover.results.length === 1 ? "result" : "results"
      } · ${discover.took_ms} ms · not saved`}
    />

    <div class="space-y-3">
      {#each discover.results as result (result.url)}
        <article class="card-sm">
          <h3 class="text-sm font-semibold break-words">
            {#if result.url}
              <a href={result.url} rel="external noreferrer noopener" target="_blank">
                {result.title || result.url}
              </a>
            {:else}
              {result.title || "Untitled result"}
            {/if}
          </h3>

          {#if result.score !== null}
            <div class="mt-1"><Badge>score {result.score.toFixed(3)}</Badge></div>
          {/if}

          <p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap">
            {(result.content || "").slice(0, 600)}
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
    </div>
  </section>
{/if}
