<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { Button, Field } from "mem2-ui";
  import PlugZap from "~icons/lucide/plug-zap";

  import BusyLabel from "#lib/collector/BusyLabel.svelte";
  import CheckResultsList from "#lib/collector/CheckResultsList.svelte";
  import { modalDialog } from "#lib/modal";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";

  const app = getApp();

  // Blocking first-run setup: rendered only while the store reports
  // showConnectionDialog. The attachment opens the native dialog as a
  // modal on mount — showModal(), not the "open" attribute (per MDN's
  // HTMLDialogElement page, that alone would be non-modal) — which
  // also makes the rest of the page inert, and
  // closes it on teardown, when the {#if} block unmounts it. It reads
  // no reactive state, so it runs exactly once per mount. Esc
  // (oncancel) and backdrop clicks are prevented below, and there is
  // no skip affordance — the only way out is completing setup, which
  // flips showConnectionDialog and unmounts the dialog.
  function connect(): void {
    app.completeConnectionSetup({
      onDone: (saved) => {
        if (saved) void goto(resolve("/collector?tab=sources&add=1"), { replace: true });
      },
    });
  }
</script>

{#if app.showConnectionDialog}
  {const draft = $derived(app.serverDraft)}
  <dialog
    {@attach modalDialog("input")}
    aria-labelledby="connection-setup-title"
    oncancel={(event) => event.preventDefault()}
    onclick={(event) => {
      if (event.target === event.currentTarget) event.preventDefault();
    }}
    class="border-line bg-panel text-ink m-auto w-[min(92vw,28rem)] rounded-xl border p-0 shadow-2xl backdrop:bg-black/70"
  >
    <div class="space-y-4 p-6">
      <div class="flex items-center gap-2.5">
        <img src="/favicon.svg" alt="" class="size-8 shrink-0" />
        <h2 id="connection-setup-title" class="text-lg font-semibold">
          {m.setup_title()}
        </h2>
      </div>
      <p class="text-muted text-sm">
        {m.setup_description()}
      </p>
      <div class="space-y-3">
        <Field label={m.setup_server_address_label()} hint={m.setup_server_address_hint()}>
          <input
            bind:value={draft.url}
            placeholder="http://127.0.0.1:8799"
            oninput={() => app.invalidateCheck()}
          />
        </Field>
        <Field label={m.setup_api_key_label()} hint={m.setup_api_key_hint()}>
          <input
            type="password"
            autocomplete="off"
            bind:value={draft.api_key}
            placeholder={m.setup_api_key_placeholder()}
            oninput={() => app.invalidateCheck()}
          />
        </Field>
      </div>
      {#if app.wizardChecked === true}
        <p class="text-sm font-medium">{m.setup_connected()}</p>
      {:else if app.wizardChecked === false}
        <p class="text-err text-sm">
          {m.setup_unreachable()}
        </p>
      {/if}
      <CheckResultsList results={app.checkResults} />
      <div class="flex flex-wrap items-center gap-2">
        <Button disabled={app.busy !== null} onclick={() => app.wizardTestConnection()}
          ><PlugZap class="size-4 shrink-0" aria-hidden="true" />{m.setup_test_connection()}</Button
        >
        <BusyLabel />
        <span class="flex-1"></span>
        <Button
          variant="primary"
          disabled={app.busy !== null || !draft.url.trim()}
          onclick={connect}>{m.setup_connect()}</Button
        >
      </div>
    </div>
  </dialog>
{/if}
