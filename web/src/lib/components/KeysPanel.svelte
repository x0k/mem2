<script lang="ts">
  import { Alert, Badge, Button, Panel } from "mem2-ui";

  import { m } from "#lib/paraglide/messages.js";

  import { api, failureText, isUnauthorized, jsonInit } from "../api";
  import { askConfirm } from "../confirm.svelte";
  import { formatDateTime } from "../format";
  import { createQuery, createTask } from "../task.svelte";
  import type { ApiKey, NewApiKey } from "../types";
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
      actionError = m.keys_name_required();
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
    const confirmed = await askConfirm(m.keys_revoke_confirm_message({ name: key.name }), {
      title: m.keys_revoke_title(),
      confirmLabel: m.keys_revoke(),
      danger: true,
    });
    if (!confirmed) return;
    actionError = "";
    revoking = key.id;
    revokeTask.run(key);
  }
</script>

<Panel>
  <h2 class="text-lg font-semibold">{m.keys_title()}</h2>
  <p class="text-muted mt-2 text-sm leading-6">
    {m.keys_intro_before()}<code>Authorization: Bearer &lt;key&gt;</code>{m.keys_intro_after()}
  </p>
  {#if loadError || actionError}
    <Alert variant="error" class="mt-3">
      {actionError || loadError}
      {#if authError}
        {m.account_sign_in_above()}
      {/if}
    </Alert>
  {/if}
  {#if created}
    <div class="border-accent/40 bg-accent/10 mt-4 rounded-lg border p-4">
      <p class="text-ok text-sm">{m.keys_created_notice()}</p>
      <code class="bg-canvas mt-2 block overflow-x-auto rounded-md p-2 break-all">
        {created.secret}
      </code>
      <div class="mt-3 flex flex-wrap gap-2">
        <Button variant="primary" onclick={copy}
          >{copied ? m.keys_copied() : m.keys_copy_key()}</Button
        >
        <Button onclick={() => (created = null)}>{m.keys_done()}</Button>
      </div>
    </div>
  {/if}
  <form onsubmit={create} class="mt-4 mb-4 flex flex-wrap gap-2">
    <input
      class="field min-w-52 flex-1"
      placeholder={m.keys_name_placeholder()}
      aria-label={m.keys_name_aria_label()}
      bind:value={name}
    />
    <Button type="submit" variant="primary" disabled={creating}>
      {creating ? m.keys_creating() : m.keys_create_key()}
    </Button>
  </form>
  {#if loading}
    <p class="text-muted text-sm">{m.list_loading()}</p>
  {:else if keys.length === 0}
    <p class="text-muted text-sm">{m.keys_empty()}</p>
  {:else}
    <div class="overflow-x-auto">
      <table class="table-base">
        <thead>
          <tr
            ><th>{m.keys_column_name()}</th><th>{m.keys_column_prefix()}</th><th
              >{m.keys_column_created()}</th
            ><th>{m.keys_column_last_used()}</th><th></th></tr
          >
        </thead>
        <tbody>
          {#each keys as key (key.id)}
            <tr>
              <td>
                {key.name}
                {#if key.revoked_at}
                  <Badge variant="error" class="ml-1">{m.keys_revoked()}</Badge>
                {/if}
              </td>
              <td class="font-mono text-xs">{key.prefix}…</td>
              <td class="text-muted">{formatDateTime(key.created_at)}</td>
              <td class="text-muted"
                >{key.last_used_at ? formatDateTime(key.last_used_at) : m.keys_never()}</td
              >
              <td class="text-right">
                {#if !key.revoked_at}
                  <Button
                    size="sm"
                    variant="danger"
                    onclick={() => revoke(key)}
                    disabled={revokeTask.isProcessing}
                  >
                    {revoking === key.id ? m.keys_revoking() : m.keys_revoke()}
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
