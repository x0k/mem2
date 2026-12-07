<script lang="ts">
  import { icons } from "../icons";
  import PanelHead from "./PanelHead.svelte";

  let {
    server = $bindable(""),
    apiKey = $bindable(""),
    insecureHint,
    testing,
    testResult,
    onsave,
    ontest,
    oncreatekey,
    ondirty,
  }: {
    server: string;
    apiKey: string;
    insecureHint: string;
    testing: boolean;
    testResult: { ok: boolean; title: string; detail: string } | null;
    onsave: () => void;
    ontest: () => void;
    oncreatekey: () => void;
    ondirty: () => void;
  } = $props();

  const ConnectionIcon = icons.connection;
  const SaveIcon = icons.save;
  const LoaderIcon = icons.loading;
  const KeyIcon = icons.key;
  const ServerIcon = icons.server;
  const CheckIcon = icons.check;
  const FailedIcon = icons.failed;
</script>

<PanelHead icon={ConnectionIcon} title="Connection">
  Point the extension at your mem2 server. Pages are read in this browser; mem2
  receives the extracted text, title and URL and never fetches the page itself.
</PanelHead>

<div class="panel-body form-grid">
  <label class="field span-all">
    <span class="field-label">
      <ServerIcon class="icon-sm" aria-hidden="true" /> Server URL
    </span>
    <input
      type="url"
      spellcheck="false"
      placeholder="http://127.0.0.1:8799"
      bind:value={server}
      oninput={ondirty}
    />
    {#if insecureHint}
      <span class="hint warn">{insecureHint}</span>
    {/if}
  </label>

  <label class="field span-all">
    <span class="field-label">
      <KeyIcon class="icon-sm" aria-hidden="true" /> API key
    </span>
    <input
      type="password"
      spellcheck="false"
      autocomplete="off"
      placeholder="mem2_…"
      bind:value={apiKey}
      oninput={ondirty}
    />
    <span class="hint">
      Create one in mem2 under <strong>Settings → API keys</strong>. The key can
      capture and search; it cannot manage other keys.
    </span>
  </label>

  <div class="actions span-all">
    <button class="with-icon" onclick={onsave}>
      <SaveIcon class="icon-sm" aria-hidden="true" /> Save connection
    </button>
    <button class="secondary with-icon" disabled={testing} onclick={ontest}>
      {#if testing}
        <LoaderIcon class="icon-sm spin" aria-hidden="true" /> Testing…
      {:else}
        <ConnectionIcon class="icon-sm" aria-hidden="true" /> Test connection
      {/if}
    </button>
    <button class="secondary with-icon" type="button" onclick={oncreatekey}>
      <KeyIcon class="icon-sm" aria-hidden="true" /> Create API key
    </button>
  </div>

  {#if testResult}
    {@const ResultIcon = testResult.ok ? CheckIcon : FailedIcon}
    <div
      class="test-result {testResult.ok ? 'ok' : 'err'} span-all"
      role="status"
    >
      <span class="test-icon" aria-hidden="true">
        <ResultIcon class="icon-md" />
      </span>
      <div class="test-copy">
        <strong>{testResult.title}</strong>
        <span>{testResult.detail}</span>
      </div>
    </div>
  {/if}
</div>

<style>
  .form-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 18px;
  }

  .span-all {
    grid-column: 1 / -1;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    color: var(--dim);
    font-size: 13px;
  }

  .field-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--fg);
    font-weight: 600;
  }

  .field input {
    margin: 0;
  }

  .actions {
    margin-top: 8px;
  }

  .test-result {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 13px 15px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
  }

  .test-result.ok {
    border-color: #2e5c37;
    background: color-mix(in srgb, var(--ok) 6%, var(--panel));
  }

  .test-result.err {
    border-color: #5c2e2e;
    background: color-mix(in srgb, var(--err) 6%, var(--panel));
  }

  .test-icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: color-mix(in srgb, var(--dim) 12%, transparent);
    color: var(--dim);
  }

  .test-result.ok .test-icon {
    background: color-mix(in srgb, var(--ok) 16%, transparent);
    color: var(--ok);
  }

  .test-result.err .test-icon {
    background: color-mix(in srgb, var(--err) 16%, transparent);
    color: var(--err);
  }

  .test-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .test-copy strong {
    color: var(--fg);
  }

  .test-result.ok .test-copy strong {
    color: var(--ok);
  }

  .test-result.err .test-copy strong {
    color: var(--err);
  }

  .test-copy span {
    color: var(--dim);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  @media (max-width: 820px) {
    .form-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
