<script lang="ts">
  import { Alert, Button, Field, PanelHead, Spinner } from "mem2-ui";

  import { icons } from "../icons";
  import { m } from "../paraglide/messages.js";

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

<PanelHead icon={ConnectionIcon} title={m.connection_title()} headingLevel={1}>
  {m.connection_description()}
</PanelHead>

<div class="panel-body form-grid">
  <!-- col-span-full alongside span-all: the scoped .span-all rule cannot
       reach Field's root element (child component), the utility can. -->
  <Field
    label={m.connection_server_url_label()}
    error={insecureHint || undefined}
    class="span-all col-span-full"
  >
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
      <KeyIcon class="icon-sm" aria-hidden="true" />
      {m.connection_api_key_label()}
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
      {m.connection_api_key_hint_before()}<strong>{m.connection_api_key_hint_strong()}</strong
      >{m.connection_api_key_hint_after()}
    </span>
  </label>

  <div class="actions span-all">
    <Button variant="primary" size="lg" onclick={onsave}>
      <SaveIcon class="icon-sm" aria-hidden="true" />
      {m.connection_save()}
    </Button>
    <Button variant="secondary" size="lg" disabled={testing} onclick={ontest}>
      {#if testing}
        <Spinner /> {m.connection_testing()}
      {:else}
        <ConnectionIcon class="icon-sm" aria-hidden="true" /> {m.connection_test()}
      {/if}
    </Button>
    <Button variant="secondary" size="lg" onclick={oncreatekey}>
      <KeyIcon class="icon-sm" aria-hidden="true" />
      {m.connection_create_api_key()}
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

  /* Colours inherit from the shared Alert (success/error text colour).
     The negative top margin centers the 32px badge on the title's
     line box (the shared Alert's text-sm line-height is 1.25rem);
     without it the badge hangs 6px below the title's center. */
  .test-icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 32px;
    height: 32px;
    margin-top: calc((1.25rem - 32px) / 2);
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
