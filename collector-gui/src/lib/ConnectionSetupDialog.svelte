<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { Button, Field } from "mem2-ui";
  import type { Attachment } from "svelte/attachments";
  import PlugZap from "~icons/lucide/plug-zap";

  import BusyLabel from "./collector/BusyLabel.svelte";
  import CheckResultsList from "./collector/CheckResultsList.svelte";
  import { getApp } from "./store.svelte";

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
  async function connect(): Promise<void> {
    const saved = await app.completeConnectionSetup();
    if (saved) void goto(resolve("/collector?tab=sources&add=1"), { replace: true });
  }

  const modalDialog: Attachment<HTMLDialogElement> = (element) => {
    element.showModal();
    element.querySelector("input")?.focus();
    return () => {
      element.close();
    };
  };
</script>

{#if app.showConnectionDialog}
  {const draft = $derived(app.serverDraft)}
  <dialog
    {@attach modalDialog}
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
          Connect to your mem2 server
        </h2>
      </div>
      <p class="text-muted text-sm">
        mem2-collect needs to know where your mem2 server is and how to sign in to it.
      </p>
      <div class="space-y-3">
        <Field
          label="Server address"
          hint="If mem2 runs on this same computer, keep http://127.0.0.1:8799. Otherwise use the address where your server runs, like https://mem.example.com."
        >
          <input
            bind:value={draft.url}
            placeholder="http://127.0.0.1:8799"
            oninput={() => app.invalidateCheck()}
          />
        </Field>
        <Field
          label="API key"
          hint="Stored in your OS keyring on this device and used immediately — no restart or environment setup needed. Or leave blank to use a MEM2_API_KEY environment variable if one is already set."
        >
          <input
            type="password"
            autocomplete="off"
            bind:value={draft.api_key}
            placeholder="Paste your server API key"
            oninput={() => app.invalidateCheck()}
          />
        </Field>
      </div>
      {#if app.wizardChecked === true}
        <p class="text-sm font-medium">Connected — the server answered.</p>
      {:else if app.wizardChecked === false}
        <p class="text-err text-sm">
          Couldn't reach the server with those settings. You can still continue and fix this later
          in Settings.
        </p>
      {/if}
      <CheckResultsList results={app.checkResults} />
      <div class="flex flex-wrap items-center gap-2">
        <Button disabled={app.busy !== null} onclick={() => void app.wizardTestConnection()}
          ><PlugZap class="size-4 shrink-0" aria-hidden="true" />Test the connection</Button
        >
        <BusyLabel />
        <span class="flex-1"></span>
        <Button
          variant="primary"
          disabled={app.busy !== null || !draft.url.trim()}
          onclick={() => void connect()}>Connect</Button
        >
      </div>
    </div>
  </dialog>
{/if}
