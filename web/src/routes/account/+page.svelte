<script lang="ts">
  import { resolve } from "$app/paths";

  import { api, failureText, forgetToken, getToken, isUnauthorized, setToken } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Button from "#lib/components/Button.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import { beginOidcLogin } from "#lib/oidc.ts";
  import { createQuery } from "#lib/task.svelte.ts";
  import type { Health, Me } from "#lib/types.ts";

  const healthQuery = createQuery({
    execute: (signal: AbortSignal) => api<Health>("/health", { signal }),
    deps: (): [] => [],
  });

  const meQuery = createQuery({
    execute: (signal: AbortSignal) => api<Me>("/api/me", { signal }),
    deps: (): [] => [],
  });

  let health = $derived(healthQuery.current ?? null);
  let healthError = $derived(healthQuery.error ? failureText(healthQuery.error) : "");
  let me = $derived(meQuery.current ?? null);
  let meError = $derived(meQuery.error ? failureText(meQuery.error) : "");
  let authError = $derived(
    meQuery.error?.reason === "error" && isUnauthorized(meQuery.error.error),
  );
  let saving = $derived(meQuery.isProcessing);

  let tokenDraft = $state(getToken());
  let signingIn = $state(false);
  let loginError = $state("");

  function signInWithToken(event?: SubmitEvent): void {
    event?.preventDefault();
    setToken(tokenDraft);
    tokenDraft = getToken();
    meQuery.run();
  }

  function forget(): void {
    forgetToken();
    tokenDraft = "";
    meQuery.clear();
    meQuery.current = undefined;
  }

  async function oidc(): Promise<void> {
    signingIn = true;
    loginError = "";
    try {
      await beginOidcLogin();
    } catch (problem) {
      loginError = failureText({ reason: "error", error: problem });
      signingIn = false;
    }
  }
</script>

<Panel>
  <h1 class="text-lg font-semibold">Account</h1>
  {#if healthError}
    <div class="mt-3"><Alert variant="error">{healthError}</Alert></div>
  {/if}
  {#if health}
    <div class="mt-3 overflow-x-auto">
      <table class="table-base">
        <tbody>
          <tr><th>Authentication</th><td>{health.auth_mode}</td></tr>
          <tr><th>Backend</th><td>{health.db_backend}</td></tr>
          <tr><th>Schema</th><td>{health.schema_version}</td></tr>
          <tr>
            <th>Embeddings</th>
            <td>{health.embedding_model} · {health.embedding_dim} dims</td>
          </tr>
          {#if health.counts}
            <tr>
              <th>Archive</th>
              <td>{health.counts.documents} documents · {health.counts.chunks} chunks</td>
            </tr>
          {/if}
          {#if health.oidc_issuer}
            <tr><th>OIDC issuer</th><td class="font-mono text-xs">{health.oidc_issuer}</td></tr>
          {/if}
        </tbody>
      </table>
    </div>
  {/if}
</Panel>

<Panel>
  <h2 class="text-lg font-semibold">Session</h2>

  {#if health?.auth_mode === "oidc"}
    <p class="text-muted mt-2 text-sm leading-6">
      Sign in through the identity provider. mem2 uses the authorization-code flow with PKCE: no
      client secret is stored in the browser or the server.
    </p>
    <div class="mt-3 flex flex-wrap gap-2">
      <Button variant="primary" onclick={oidc} disabled={signingIn}>
        {signingIn ? "Redirecting…" : "Sign in with OIDC"}
      </Button>
      {#if getToken()}<Button onclick={forget}>Sign out</Button>{/if}
    </div>
    {#if loginError}
      <div class="mt-3"><Alert variant="error">{loginError}</Alert></div>
    {/if}
    <p class="text-muted mt-3 text-sm">
      Leave the token field below empty in OIDC mode. A token is still accepted there for scripts
      and API keys.
    </p>
  {:else if health?.auth_mode === "forward-auth"}
    <p class="text-muted mt-2 text-sm leading-6">
      This instance trusts the reverse proxy in front of it. There is no token to enter here; the
      proxy adds <code>Remote-User</code> to every request.
    </p>
  {:else}
    <p class="text-muted mt-2 text-sm leading-6">
      This instance uses a static bearer token. Paste <code>MEM2_TOKEN</code> here, or use an API
      key from <a href={resolve("/keys")}>Keys</a>. The value stays in this browser's localStorage.
    </p>
  {/if}

  <form onsubmit={signInWithToken} class="mt-3 flex flex-wrap gap-2">
    <input
      type="password"
      class="field min-w-52 flex-1"
      placeholder="bearer token or API key"
      autocomplete="off"
      bind:value={tokenDraft}
      aria-label="bearer token"
    />
    <Button type="submit" variant="primary" disabled={saving}>
      {saving ? "Checking…" : "Use token"}
    </Button>
    <Button onclick={forget}>Forget</Button>
  </form>

  {#if meError}
    <div class="mt-3">
      <Alert variant="error">
        {meError}
        {#if authError}
          · sign in above, or use an API key from <a href={resolve("/keys")}>Keys</a>{/if}
      </Alert>
    </div>
  {:else if me}
    <div class="mt-3">
      <Alert variant="success">
        Signed in as <strong>{me.user.display_name}</strong>
        <span class="text-muted">({me.user.issuer} / {me.user.subject})</span>
      </Alert>
    </div>
  {/if}
</Panel>

<Panel>
  <h2 class="text-lg font-semibold">Keys</h2>
  <p class="text-muted mt-2 text-sm">
    Manage API keys for the browser extension and other clients.
  </p>
  <p class="mt-3"><a href={resolve("/keys")}>Open Keys →</a></p>
</Panel>
