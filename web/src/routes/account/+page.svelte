<script lang="ts">
  import { Alert, Button, Panel } from "mem2-ui";

  import { api, clearSession, createSession, failureText, isUnauthorized } from "#lib/api.ts";
  import KeysPanel from "#lib/components/KeysPanel.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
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
  let saving = $state(false);
  let tokenDraft = $state("");
  let signingIn = $state(false);
  let loginError = $state("");
  let sessionError = $state("");
  let deletingAll = $state(false);
  let deleteAllError = $state("");
  let deleteAllResult = $state("");
  let resettingReviews = $state(false);
  let resetReviewsError = $state("");
  let resetReviewsResult = $state("");
  async function signInWithToken(event?: SubmitEvent): Promise<void> {
    event?.preventDefault();
    saving = true;
    sessionError = "";
    try {
      await createSession(tokenDraft);
      tokenDraft = "";
      meQuery.run();
    } catch (problem) {
      sessionError = failureText({ reason: "error", error: problem });
    } finally {
      saving = false;
    }
  }
  async function forget(): Promise<void> {
    sessionError = "";
    try {
      await clearSession();
    } catch (problem) {
      sessionError = failureText({ reason: "error", error: problem });
      return;
    }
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
  async function resetReviews(): Promise<void> {
    const confirmed = await askConfirm(
      "Make every deferred review due now? Deferred documents become eligible for review on the consolidation worker's next pass. Settled documents are not affected.",
      {
        title: "Reset deferred reviews",
        confirmLabel: "Reset reviews",
      },
    );
    if (!confirmed) return;
    resettingReviews = true;
    resetReviewsError = "";
    resetReviewsResult = "";
    try {
      const result = await api<{ reset: number }>("/consolidation/reset-reviews", {
        method: "POST",
      });
      const noun = result.reset === 1 ? "review" : "reviews";
      resetReviewsResult =
        result.reset === 0
          ? "No deferred reviews to reset."
          : `Reset ${result.reset} deferred ${noun}; due on the worker's next pass.`;
    } catch (problem) {
      resetReviewsError = failureText({ reason: "error", error: problem });
    } finally {
      resettingReviews = false;
    }
  }
  async function deleteAll(): Promise<void> {
    const confirmed = await askConfirm(
      "Delete every memory you captured? This removes all documents, chunks and embeddings from this account. It cannot be undone.",
      {
        title: "Delete all memories",
        confirmLabel: "Delete everything",
        danger: true,
      },
    );
    if (!confirmed) return;
    deletingAll = true;
    deleteAllError = "";
    deleteAllResult = "";
    try {
      const result = await api<{ deleted: number }>("/documents", { method: "DELETE" });
      const noun = result.deleted === 1 ? "memory" : "memories";
      deleteAllResult = `Deleted ${result.deleted} ${noun}.`;
      healthQuery.run();
    } catch (problem) {
      deleteAllError = failureText({ reason: "error", error: problem });
    } finally {
      deletingAll = false;
    }
  }
</script>

<Panel title="Session">
  {#if health?.auth_mode === "oidc"}
    <p class="text-muted text-sm leading-6">
      Sign in through the identity provider. mem2 uses the authorization-code flow with PKCE: no
      client secret is stored in the browser or the server.
    </p>
    <div class="mt-3 flex flex-wrap gap-2">
      <Button variant="primary" onclick={oidc} disabled={signingIn}>
        {signingIn ? "Redirecting…" : "Sign in with OIDC"}
      </Button>
      {#if me}<Button onclick={forget}>Sign out</Button>{/if}
    </div>
    {#if loginError}
      <Alert variant="error" class="mt-3">{loginError}</Alert>
    {/if}
    <p class="text-muted mt-3 text-sm">
      Leave the token field below empty in OIDC mode. Scripts and the browser extension still send a
      JWT or an API key directly as a bearer token.
    </p>
  {:else if health?.auth_mode === "forward-auth"}
    <p class="text-muted text-sm leading-6">
      This instance trusts the reverse proxy in front of it. There is no token to enter here; the
      proxy adds <code>Remote-User</code> to every request, and the app bootstraps a server-side session
      for state-changing requests.
    </p>
  {:else}
    <p class="text-muted text-sm leading-6">
      This instance uses a static bearer token. Paste <code>MEM2_TOKEN</code> here. It is exchanged for
      an opaque server-side session: the browser keeps only an HttpOnly session cookie, never the token
      itself. API keys are for clients and the browser extension, not for web sign-in.
    </p>
  {/if}
  <form onsubmit={signInWithToken} class="mt-3 flex flex-wrap gap-2">
    <input
      type="password"
      class="field min-w-52 flex-1"
      placeholder="MEM2_TOKEN or OIDC access token"
      autocomplete="off"
      bind:value={tokenDraft}
      aria-label="bearer token"
    />
    <Button type="submit" variant="primary" disabled={saving}>
      {saving ? "Checking…" : "Use token"}
    </Button>
    <Button onclick={forget}>Sign out</Button>
  </form>
  {#if sessionError}
    <Alert variant="error" class="mt-3">{sessionError}</Alert>
  {/if}
  {#if meError}
    <Alert variant="error" class="mt-3">
      {meError}
      {#if authError}
        · sign in above{/if}
    </Alert>
  {:else if me}
    <Alert variant="success" class="mt-3">
      Signed in as <strong>{me.user.display_name}</strong>
      <span class="text-muted">({me.user.issuer} / {me.user.subject})</span>
    </Alert>
  {/if}
</Panel>
<KeysPanel />
<Panel title="Instance">
  {#if healthError}
    <Alert variant="error" class="mt-3">{healthError}</Alert>
  {/if}
  {#if health}
    <div class="mt-3 overflow-x-auto">
      <table class="table-base">
        <tbody>
          <tr><th>Version</th><td>{health.version}</td></tr>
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
<Panel title="Danger zone">
  <p class="text-muted text-sm leading-6">
    Make every deferred review due now: documents whose consolidation deadline is in the future
    become eligible for review on the worker's next pass. Settled documents and your API keys are
    not affected.
  </p>
  <div class="mt-3 flex flex-wrap items-center gap-2">
    <Button variant="danger" onclick={resetReviews} disabled={resettingReviews}>
      {resettingReviews ? "Resetting…" : "Reset deferred reviews"}
    </Button>
  </div>
  {#if resetReviewsError}
    <Alert variant="error" class="mt-3">{resetReviewsError}</Alert>
  {/if}
  {#if resetReviewsResult}
    <Alert variant="success" class="mt-3">{resetReviewsResult}</Alert>
  {/if}
  <p class="text-muted mt-6 text-sm leading-6">
    Remove every memory captured by this account: documents, chunks, embeddings and capture history.
    Other users and your API keys are not affected. This cannot be undone.
  </p>
  <div class="mt-3 flex flex-wrap items-center gap-2">
    <Button variant="danger" onclick={deleteAll} disabled={deletingAll}>
      {deletingAll ? "Deleting…" : "Delete all memories"}
    </Button>
  </div>
  {#if deleteAllError}
    <Alert variant="error" class="mt-3">{deleteAllError}</Alert>
  {/if}
  {#if deleteAllResult}
    <Alert variant="success" class="mt-3">{deleteAllResult}</Alert>
  {/if}
</Panel>
