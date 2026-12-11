<script lang="ts">
  import { Alert, Button, Panel } from "mem2-ui";

  import { api, clearSession, createSession, failureText, isUnauthorized } from "#lib/api.ts";
  import KeysPanel from "#lib/components/KeysPanel.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import { beginOidcLogin } from "#lib/oidc.ts";
  import { m } from "#lib/paraglide/messages.js";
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
    const confirmed = await askConfirm(m.account_reset_confirm_message(), {
      title: m.account_reset_deferred_reviews(),
      confirmLabel: m.account_reset_confirm_label(),
    });
    if (!confirmed) return;
    resettingReviews = true;
    resetReviewsError = "";
    resetReviewsResult = "";
    try {
      const result = await api<{ reset: number }>("/consolidation/reset-reviews", {
        method: "POST",
      });
      resetReviewsResult =
        result.reset === 0
          ? m.account_reset_no_reviews()
          : m.account_reset_result({ count: result.reset });
    } catch (problem) {
      resetReviewsError = failureText({ reason: "error", error: problem });
    } finally {
      resettingReviews = false;
    }
  }
  async function deleteAll(): Promise<void> {
    const confirmed = await askConfirm(m.account_delete_confirm_message(), {
      title: m.account_delete_all_memories(),
      confirmLabel: m.account_delete_confirm_label(),
      danger: true,
    });
    if (!confirmed) return;
    deletingAll = true;
    deleteAllError = "";
    deleteAllResult = "";
    try {
      const result = await api<{ deleted: number }>("/documents", { method: "DELETE" });
      deleteAllResult = m.account_delete_result({ count: result.deleted });
      healthQuery.run();
    } catch (problem) {
      deleteAllError = failureText({ reason: "error", error: problem });
    } finally {
      deletingAll = false;
    }
  }
</script>

<Panel title={m.account_session_title()}>
  {#if health?.auth_mode === "oidc"}
    <p class="text-muted text-sm leading-6">
      {m.account_oidc_description()}
    </p>
    <div class="mt-3 flex flex-wrap gap-2">
      <Button variant="primary" onclick={oidc} disabled={signingIn}>
        {signingIn ? m.account_redirecting() : m.account_sign_in_oidc()}
      </Button>
      {#if me}<Button onclick={forget}>{m.account_sign_out()}</Button>{/if}
    </div>
    {#if loginError}
      <Alert variant="error" class="mt-3">{loginError}</Alert>
    {/if}
    <p class="text-muted mt-3 text-sm">
      {m.account_oidc_token_note()}
    </p>
  {:else if health?.auth_mode === "forward-auth"}
    <p class="text-muted text-sm leading-6">
      {m.account_forward_auth_before()}<code>Remote-User</code>{m.account_forward_auth_after()}
    </p>
  {:else}
    <p class="text-muted text-sm leading-6">
      {m.account_static_token_before()}<code>MEM2_TOKEN</code>{m.account_static_token_after()}
    </p>
  {/if}
  <form onsubmit={signInWithToken} class="mt-3 flex flex-wrap gap-2">
    <input
      type="password"
      class="field min-w-52 flex-1"
      placeholder={m.account_token_placeholder()}
      autocomplete="off"
      bind:value={tokenDraft}
      aria-label={m.account_token_aria_label()}
    />
    <Button type="submit" variant="primary" disabled={saving}>
      {saving ? m.account_checking() : m.account_use_token()}
    </Button>
    <Button onclick={forget}>{m.account_sign_out()}</Button>
  </form>
  {#if sessionError}
    <Alert variant="error" class="mt-3">{sessionError}</Alert>
  {/if}
  {#if meError}
    <Alert variant="error" class="mt-3">
      {meError}
      {#if authError}
        {m.account_sign_in_above()}{/if}
    </Alert>
  {:else if me}
    <Alert variant="success" class="mt-3">
      {m.account_signed_in_as()} <strong>{me.user.display_name}</strong>
      <span class="text-muted">({me.user.issuer} / {me.user.subject})</span>
    </Alert>
  {/if}
</Panel>
<KeysPanel />
<Panel title={m.account_instance_title()}>
  {#if healthError}
    <Alert variant="error" class="mt-3">{healthError}</Alert>
  {/if}
  {#if health}
    <div class="mt-3 overflow-x-auto">
      <table class="table-base">
        <tbody>
          <tr><th>{m.account_version_label()}</th><td>{health.version}</td></tr>
          <tr><th>{m.account_authentication_label()}</th><td>{health.auth_mode}</td></tr>
          <tr><th>{m.account_backend_label()}</th><td>{health.db_backend}</td></tr>
          <tr><th>{m.account_schema_label()}</th><td>{health.schema_version}</td></tr>
          <tr>
            <th>{m.account_embeddings_label()}</th>
            <td>
              {m.account_embeddings_value({
                model: health.embedding_model,
                dim: health.embedding_dim,
              })}
            </td>
          </tr>
          {#if health.counts}
            <tr>
              <th>{m.account_archive_label()}</th>
              <td>
                {m.account_archive_value({
                  documents: health.counts.documents,
                  chunks: health.counts.chunks,
                })}
              </td>
            </tr>
          {/if}
          {#if health.oidc_issuer}
            <tr
              ><th>{m.account_oidc_issuer_label()}</th><td class="font-mono text-xs"
                >{health.oidc_issuer}</td
              ></tr
            >
          {/if}
        </tbody>
      </table>
    </div>
  {/if}
</Panel>
<Panel title={m.common_danger_zone()}>
  <p class="text-muted text-sm leading-6">
    {m.account_reset_reviews_description()}
  </p>
  <div class="mt-3 flex flex-wrap items-center gap-2">
    <Button variant="danger" onclick={resetReviews} disabled={resettingReviews}>
      {resettingReviews ? m.common_resetting() : m.account_reset_deferred_reviews()}
    </Button>
  </div>
  {#if resetReviewsError}
    <Alert variant="error" class="mt-3">{resetReviewsError}</Alert>
  {/if}
  {#if resetReviewsResult}
    <Alert variant="success" class="mt-3">{resetReviewsResult}</Alert>
  {/if}
  <p class="text-muted mt-6 text-sm leading-6">
    {m.account_delete_description()}
  </p>
  <div class="mt-3 flex flex-wrap items-center gap-2">
    <Button variant="danger" onclick={deleteAll} disabled={deletingAll}>
      {deletingAll ? m.common_deleting() : m.account_delete_all_memories()}
    </Button>
  </div>
  {#if deleteAllError}
    <Alert variant="error" class="mt-3">{deleteAllError}</Alert>
  {/if}
  {#if deleteAllResult}
    <Alert variant="success" class="mt-3">{deleteAllResult}</Alert>
  {/if}
</Panel>
