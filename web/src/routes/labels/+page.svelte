<script lang="ts">
  import { api, failureText, jsonInit } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Button from "#lib/components/Button.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { createQuery, createTask } from "#lib/task.svelte.ts";
  import type { TagCount } from "#lib/types.ts";

  const tagsQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ tags: TagCount[] }>("/tags", { signal }),
    initialValue: { tags: [] as TagCount[] },
    deps: (): [] => [],
  });

  let tags = $derived(tagsQuery.current.tags);
  let loading = $derived(tagsQuery.isProcessing);
  let loadError = $derived(tagsQuery.error ? failureText(tagsQuery.error) : "");

  let actionError = $state("");
  let status = $state("");
  let editingKey = $state("");
  let renameTo = $state("");

  const renameTask = createTask({
    execute: (signal: AbortSignal, tag: TagCount, to: string) =>
      api<{ updated: number }>("/tags/rename", {
        ...jsonInit("POST", { kind: tag.kind, from: tag.label, to }),
        signal,
      }),
    onSuccess: (out, tag, to) => {
      status = `renamed ${tag.label} → ${to} on ${out.updated} document${out.updated === 1 ? "" : "s"}`;
      editingKey = "";
      tagsQuery.run();
    },
    onFailure: (failure) => {
      actionError = failureText(failure);
    },
  });

  const removeTask = createTask({
    execute: (signal: AbortSignal, tag: TagCount) => {
      const params = new URLSearchParams({ kind: tag.kind, label: tag.label });
      return api<{ deleted: number }>(`/tags?${params.toString()}`, {
        method: "DELETE",
        signal,
      });
    },
    onSuccess: (out, tag) => {
      status = `removed ${tag.label} from ${out.deleted} document${out.deleted === 1 ? "" : "s"}`;
      tagsQuery.run();
    },
    onFailure: (failure) => {
      actionError = failureText(failure);
    },
  });

  let busy = $derived(renameTask.isProcessing || removeTask.isProcessing);

  function key(tag: TagCount): string {
    return `${tag.kind}\u0000${tag.label}`;
  }

  function refresh(): void {
    actionError = "";
    tagsQuery.run();
  }

  function startRename(tag: TagCount): void {
    editingKey = key(tag);
    renameTo = tag.label;
    status = "";
    actionError = "";
  }

  function rename(tag: TagCount): void {
    const to = renameTo.trim();
    if (!to || to === tag.label) {
      editingKey = "";
      return;
    }
    actionError = "";
    status = "";
    renameTask.run(tag, to);
  }

  async function remove(tag: TagCount): Promise<void> {
    const confirmed = await askConfirm(`Remove “${tag.label}” from all ${tag.count} document(s)?`, {
      title: "Remove tag",
      confirmLabel: "Remove",
      danger: true,
    });
    if (!confirmed) return;
    actionError = "";
    status = "";
    removeTask.run(tag);
  }
</script>

<Panel>
  <div class="flex flex-wrap items-center justify-between gap-3">
    <h1 class="text-lg font-semibold">Tags</h1>
    <Button onclick={refresh} disabled={loading}>Refresh</Button>
  </div>
  <p class="text-muted mt-2 text-sm leading-6">
    Tags live on documents, so there is nothing to create here. The tagging worker extracts them on
    capture and refreshes them on recapture; manual tags (<span
      class="border-accent/40 text-accent rounded-full border px-2 py-0.5 text-xs">user</span
    >) are added from a document page and persist. Rename or remove a label here to change it
    everywhere it appears.
  </p>

  {#if loadError || actionError}
    <div class="mt-3">
      <Alert variant="error">{actionError || loadError}</Alert>
    </div>
  {/if}
  {#if status}
    <div class="mt-3">
      <Alert variant="success">{status}</Alert>
    </div>
  {/if}

  {#if loading}
    <p class="text-muted mt-3 text-sm">loading…</p>
  {:else if tags.length === 0}
    <p class="text-muted mt-3 text-sm">
      No tags yet. Capture a page and let the tagging worker run, or open a document and add a
      manual tag there.
    </p>
  {:else}
    <div class="mt-4 overflow-x-auto">
      <table class="table-base">
        <thead>
          <tr><th>Kind</th><th>Label</th><th>Documents</th><th></th></tr>
        </thead>
        <tbody>
          {#each tags as tag (key(tag))}
            <tr>
              <td class="text-muted">{tag.kind}</td>
              <td>
                {#if editingKey === key(tag)}
                  <form
                    class="flex flex-wrap items-center gap-2"
                    onsubmit={(event) => {
                      event.preventDefault();
                      rename(tag);
                    }}
                  >
                    <input class="field-sm" bind:value={renameTo} aria-label="new label" />
                    <Button type="submit" size="sm" variant="primary" disabled={busy}>Save</Button>
                    <Button size="sm" onclick={() => (editingKey = "")}>Cancel</Button>
                  </form>
                {:else}
                  <span
                    class={[
                      "inline-flex rounded-full border px-2 py-0.5 text-xs",
                      tag.kind === "user"
                        ? "border-accent/40 text-accent"
                        : "border-line text-muted",
                    ]}
                  >
                    {tag.label}
                  </span>
                {/if}
              </td>
              <td>{tag.count}</td>
              <td>
                <div class="flex flex-wrap justify-end gap-2">
                  <Button size="sm" onclick={() => startRename(tag)} disabled={busy}>Rename</Button>
                  <Button size="sm" variant="danger" onclick={() => remove(tag)} disabled={busy}>
                    Remove
                  </Button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</Panel>
