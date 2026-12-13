<script lang="ts">
  import { createQuery, createTask } from "../src/lib/task.svelte";
  import { recorder } from "./taskTestUtils";

  /// Fixture for `task.svelte.test.ts`: wires `createQuery` and `createTask` to
  /// the DOM so a test can watch the runtime through locators. The `harness`
  /// object is filled in by the test with the recorded `execute` calls, so every
  /// call can be resolved or rejected by hand instead of racing wall-clock
  /// sleeps. Test scaffolding only — nothing here ships.

  let { harness }: { harness: Harness } = $props();

  type Harness = {
    query: {
      calls: { args: readonly unknown[]; signal: AbortSignal }[];
      resolve: (index: number, value?: string) => void;
      reject: (index: number, error: unknown) => void;
    };
    lazyQuery: {
      calls: { args: readonly unknown[]; signal: AbortSignal }[];
      resolve: (index: number, value?: string) => void;
    };
    task: {
      calls: { args: readonly unknown[]; signal: AbortSignal }[];
      resolve: (index: number, value?: string) => void;
    };
    runTask: () => void;
    runLazyQuery: () => void;
    setArgs: (count: number, mode: string) => void;
  };

  const queries = recorder<[number, string]>();
  const lazy = recorder<[]>();
  const tasks = recorder<[]>();

  let count = $state(0);
  let mode = $state("exact");

  const modes = ["exact", "fuzzy"];

  const query = createQuery<[number, string], string>({
    execute: (signal, n, m) => queries.execute(signal, n, m),
    deps: () => [count, mode],
    initialValue: "seed",
  });

  // No `deps`, no `initialValue`: nothing loads until the caller runs it, and
  // `current` starts undefined.
  const lazyQuery = createQuery({ execute: (signal) => lazy.execute(signal) });

  const task = createTask<[], string, unknown>({
    execute: (signal) => tasks.execute(signal),
    delayedMs: 10000,
    timeoutMs: 30000,
  });

  // `harness` is a plain (non-reactive) object the test fills with its own
  // `resolve`/`reject` handles, so writing into it is one-way plumbing.
  $effect(() => {
    harness.query = { calls: queries.calls, resolve: queries.resolve, reject: queries.rejects };
    harness.lazyQuery = { calls: lazy.calls, resolve: lazy.resolve };
    harness.task = { calls: tasks.calls, resolve: tasks.resolve };
    harness.runTask = () => task.run();
    harness.runLazyQuery = () => lazyQuery.run();
    harness.setArgs = (nextCount: number, nextMode: string) => {
      count = nextCount;
      mode = nextMode;
    };
  });
</script>

<p data-testid="query-status">{query.status}</p>
<p data-testid="query-value">{query.current ?? "none"}</p>
<p data-testid="query-error">{query.error?.reason ?? "none"}</p>

<p data-testid="lazy-status">{lazyQuery.status}</p>
<p data-testid="lazy-value">{lazyQuery.current ?? "none"}</p>
<button type="button" onclick={harness.runLazyQuery}>Run lazy query</button>

<p data-testid="task-status">{task.status}</p>

<output data-testid="args">{count}:{mode}</output>
<button type="button" onclick={() => harness.setArgs(count + 1, mode)}>Bump count</button>
<button type="button" onclick={harness.runTask}>Run task</button>

<label>
  Mode
  <select value={mode} onchange={(event) => (mode = event.currentTarget.value)}>
    {#each modes as option (option)}
      <option value={option}>{option}</option>
    {/each}
  </select>
</label>
