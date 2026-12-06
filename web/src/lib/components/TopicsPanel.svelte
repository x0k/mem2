<script lang="ts">
  import { api, failureText, jsonInit } from "../api";
  import { createQuery, createTask } from "../task.svelte";
  import type { Topic } from "../types";
  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";

  const topicsQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ topics: Topic[] }>("/topics", { signal }),
    initialValue: { topics: [] as Topic[] },
    deps: (): [] => [],
  });

  let draft = $state<Topic[]>([]);
  let seeded = $state(false);
  let actionError = $state("");
  let status = $state("");

  $effect(() => {
    const loaded = topicsQuery.current.topics;
    if (!seeded && loaded.length > 0) {
      draft = loaded.map((topic) => ({ ...topic }));
      seeded = true;
    }
  });

  let loading = $derived(topicsQuery.isProcessing && !seeded);
  let loadError = $derived(topicsQuery.error ? failureText(topicsQuery.error) : "");

  const saveTask = createTask({
    execute: (signal: AbortSignal, topics: Topic[]) =>
      api<{ topics: Topic[] }>("/topics", { ...jsonInit("PUT", { topics }), signal }),
    onSuccess: (out) => {
      draft = out.topics.map((topic) => ({ ...topic }));
      seeded = true;
      actionError = "";
      status = "Topics saved. New captures use this list.";
    },
    onFailure: (failure) => {
      status = "";
      actionError = failureText(failure);
    },
  });

  let saving = $derived(saveTask.isProcessing);

  function addTopic(): void {
    if (draft.length >= 12) return;
    draft.push({ label: "", description: "" });
    status = "";
  }

  function removeTopic(index: number): void {
    if (draft.length <= 2) return;
    draft.splice(index, 1);
    status = "";
  }

  function validate(topics: Topic[]): string {
    if (topics.length < 2 || topics.length > 12) return "Keep between 2 and 12 topics.";
    const seen: string[] = [];
    for (const [index, topic] of topics.entries()) {
      const label = topic.label.trim().toLowerCase();
      if (!label) return `Topic ${index + 1} needs a label.`;
      if (label.length > 32) return `Topic ${index + 1} label is longer than 32 characters.`;
      if (!/^[a-z0-9_-]+$/.test(label)) {
        return `Topic ${index + 1} may only contain letters, digits, '-' and '_'.`;
      }
      if (seen.includes(label)) return `Topic ${label} is repeated.`;
      seen.push(label);
      if (topic.description.trim().length > 100) {
        return `Topic ${index + 1} description is longer than 100 characters.`;
      }
    }
    return "";
  }

  function save(): void {
    actionError = "";
    status = "";
    const problem = validate(draft);
    if (problem) {
      actionError = problem;
      return;
    }
    saveTask.run(
      draft.map((topic) => {
        const label = topic.label.trim().toLowerCase();
        return { label, description: topic.description.trim() || label };
      }),
    );
  }
</script>

<Panel
  title="Topics"
  description="The labels the tagging worker chooses from. Each user has their own list; a new list starts from the server default."
>
  {#if loadError}
    <div class="mt-3"><Alert variant="error">{loadError}</Alert></div>
  {/if}
  {#if actionError}
    <div class="mt-3"><Alert variant="error">{actionError}</Alert></div>
  {/if}
  {#if status}
    <div class="mt-3"><Alert variant="success">{status}</Alert></div>
  {/if}

  {#if loading}
    <p class="text-muted mt-3 text-sm">loading…</p>
  {:else}
    <div class="mt-3 space-y-2">
      {#each draft as topic, index (index)}
        <div class="grid gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)_auto]">
          <input
            class="field"
            placeholder="label"
            aria-label={`topic ${index + 1} label`}
            bind:value={topic.label}
          />
          <input
            class="field"
            placeholder="what belongs in this topic"
            aria-label={`topic ${index + 1} description`}
            bind:value={topic.description}
          />
          <Button
            size="sm"
            variant="danger"
            onclick={() => removeTopic(index)}
            disabled={draft.length <= 2}
          >
            Remove
          </Button>
        </div>
      {/each}
    </div>

    <div class="mt-3 flex flex-wrap gap-2">
      <Button onclick={addTopic} disabled={draft.length >= 12}>Add topic</Button>
      <Button variant="primary" onclick={save} disabled={saving}>
        {saving ? "Saving…" : "Save topics"}
      </Button>
    </div>

    <p class="text-muted mt-3 text-sm">
      Changes apply to future tagging. Existing documents keep their current labels until they are
      tagged again.
    </p>
  {/if}
</Panel>
