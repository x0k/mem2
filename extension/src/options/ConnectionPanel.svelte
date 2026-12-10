<script lang="ts">
  import { Alert, Button, Field, PanelHead, Spinner } from "mem2-ui";

  import { icons } from "../icons";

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
  const KeyIcon = icons.key;
  const CheckIcon = icons.check;
  const FailedIcon = icons.failed;
</script>

<PanelHead icon={ConnectionIcon} title="Connection" headingLevel={1}>
  Point the extension at your mem2 server. Pages are read in this browser; mem2 receives the
  extracted text, title and URL and never fetches the page itself.
</PanelHead>

<div class="panel-body form-grid">
  <!-- col-span-full alongside span-all: the scoped .span-all rule cannot
       reach Field's root element (child component), the utility can. -->
  <Field label="Server URL" error={insecureHint || undefined} class="span-all col-span-full">
    <input
      type="url"
      spellcheck="false"
      placeholder="http://127.0.0.1:8799"
      bind:value={server}
      oninput={ondirty}
    />
  </Field>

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
      Create one in mem2 under <strong>Settings → API keys</strong>. The key can capture and search;
      it cannot manage other keys.
    </span>
  </label>

  <div class="actions span-all">
    <Button variant="primary" size="lg" onclick={onsave}>
      <SaveIcon class="icon-sm" aria-hidden="true" /> Save connection
    </Button>
    <Button variant="secondary" size="lg" disabled={testing} onclick={ontest}>
      {#if testing}
        <Spinner /> Testing…
      {:else}
        <ConnectionIcon class="icon-sm" aria-hidden="true" /> Test connection
      {/if}
    </Button>
    <Button variant="secondary" size="lg" onclick={oncreatekey}>
      <KeyIcon class="icon-sm" aria-hidden="true" /> Create API key
    </Button>
  </div>

  {#if testResult}
    {const ResultIcon = $derived(testResult.ok ? CheckIcon : FailedIcon)}
    <!-- col-span-full alongside span-all: see the Field note above. -->
    <Alert variant={testResult.ok ? "success" : "error"} class="span-all col-span-full">
      <div class="test-row">
        <span class="test-icon" aria-hidden="true">
          <ResultIcon class="icon-md" />
        </span>
        <div class="test-copy">
          <strong>{testResult.title}</strong>
          <span>{testResult.detail}</span>
        </div>
      </div>
    </Alert>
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

  .test-row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
  }

  /* Colours inherit from the shared Alert (success/error text colour). */
  .test-icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: color-mix(in srgb, currentColor 16%, transparent);
  }

  .test-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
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
