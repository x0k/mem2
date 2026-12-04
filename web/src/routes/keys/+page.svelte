<script lang="ts">
  import { resolve } from "$app/paths";

  import { api, failureText, isUnauthorized, jsonInit } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Button from "#lib/components/Button.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { formatDateTime } from "#lib/format.ts";
  import { createQuery, createTask } from "#lib/task.svelte.ts";
  import type { ApiKey, NewApiKey } from "#lib/types.ts";

  const keysQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ keys: ApiKey[] }>("/api/keys", { signal }),
    initialValue: { keys: [] as ApiKey[] },
    deps: (): [] => [],
  });

  let keys = $derived(keysQuery.current.keys);
  let loading = $derived(keysQuery.isProcessing);
  let loadError = $derived(keysQuery.error ? failureText(keysQuery.error) : "");
  let authError = $derived(
    keysQuery.error?.reason === "error" && isUnauthorized(keysQuery.error.error),
  );

  let actionError = $state("");
  let name = $state("");
  let created = $state<NewApiKey | null>(null);
  let copied = $state(false);
  let revoking = $state("");

  const createKeyTask = createTask({
    execute: (signal: AbortSignal, keyName: string) =>
      api<NewApiKey>("/api/keys", {
        ...jsonInit("POST", { name: keyName }),
        signal,
      }),
    onSuccess: (key) => {
      created = key;
      name = "";
      copied = false;
      keysQuery.run();
    },
    onFailure: (failure) => {
      actionError = failureText(failure);
    },
  });

  const revokeTask = createTask({
    execute: (signal: AbortSignal, key: ApiKey) =>
      api(`/api/keys/${encodeURIComponent(key.id)}`, { method: "DELETE", signal }),
    onSuccess: (_result, key) => {
      revoking = "";
      if (created?.key.id === key.id) created = null;
      keysQuery.run();
    },
    onFailure: (failure) => {
      revoking = "";
      actionError = failureText(failure);
    },
  });

  let creating = $derived(createKeyTask.isProcessing);

  function create(event?: SubmitEvent): void {
    event?.preventDefault();
    const keyName = name.trim();
    if (!keyName) {
      actionError = "give the key a name, so you can tell it apart later";
      return;
    }
    actionError = "";
    copied = false;
    createKeyTask.run(keyName);
  }

  async function copy(): Promise<void> {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(created.secret);
      copied = true;
    } catch {
      copied = false;
    }
  }

  async function revoke(key: ApiKey): Promise<void> {
    const confirmed = await askConfirm(
      `Revoke “${key.name}”? Requests using it stop working immediately.`,
      {
        title: "Revoke API key",
        confirmLabel: "Revoke",
        danger: true,
      },
    );
    if (!confirmed) return;
    actionError = "";
    revoking = key.id;
    revokeTask.run(key);
  }
</script>

<Panel>
  <h1 class="text-lg font-semibold">API keys</h1>
  <p class="text-muted mt-2 text-sm leading-6">
    Use these in the browser extension and scripts: <code>Authorization: Bearer &lt;key&gt;</code>.
    A key is shown once. Revocation is immediate; the key list keeps a revoked entry so you can see
    what was used and when.
  </p>

  {#if loadError || actionError}
    <div class="mt-3">
      <Alert variant="error">
        {actionError || loadError}
        {#if authError}
          · <a href={resolve("/account")}>open Account</a>{/if}
      </Alert>
    </div>
  {/if}

  {#if created}
    <div class="border-accent/40 bg-accent/10 mt-4 rounded-lg border p-4">
      <p class="text-ok text-sm">Copy this key now. It will not be shown again.</p>
      <code class="bg-canvas mt-2 block overflow-x-auto rounded-md p-2 break-all">
        {created.secret}
      </code>
      <div class="mt-3 flex flex-wrap gap-2">
        <Button variant="primary" onclick={copy}>{copied ? "Copied" : "Copy key"}</Button>
        <Button onclick={() => (created = null)}>Done</Button>
      </div>
    </div>
  {/if}

  <form onsubmit={create} class="mt-4 mb-4 flex flex-wrap gap-2">
    <input
      class="field min-w-52 flex-1"
      placeholder="key name, e.g. browser extension"
      aria-label="key name"
      bind:value={name}
    />
    <Button type="submit" variant="primary" disabled={creating}>
      {creating ? "Creating…" : "Create key"}
    </Button>
  </form>

  {#if loading}
    <p class="text-muted text-sm">loading…</p>
  {:else if keys.length === 0}
    <p class="text-muted text-sm">No keys yet.</p>
  {:else}
    <div class="overflow-x-auto">
      <table class="table-base">
        <thead>
          <tr><th>Name</th><th>Prefix</th><th>Created</th><th>Last used</th><th></th></tr>
        </thead>
        <tbody>
          {#each keys as key (key.id)}
            <tr>
              <td>
                {key.name}
                {#if key.revoked_at}
                  <span class="border-err/40 text-err ml-1 rounded-full border px-2 py-0.5 text-xs">
                    revoked
                  </span>
                {/if}
              </td>
              <td class="font-mono text-xs">{key.prefix}…</td>
              <td class="text-muted">{formatDateTime(key.created_at)}</td>
              <td class="text-muted"
                >{key.last_used_at ? formatDateTime(key.last_used_at) : "never"}</td
              >
              <td class="text-right">
                {#if !key.revoked_at}
                  <Button
                    size="sm"
                    variant="danger"
                    onclick={() => revoke(key)}
                    disabled={revokeTask.isProcessing}
                  >
                    {revoking === key.id ? "Revoking…" : "Revoke"}
                  </Button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</Panel>
