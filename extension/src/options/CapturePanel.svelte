<script lang="ts">
  import type { Edge } from "@xyflow/svelte";

  import { icons } from "../icons";
  import type { FlowNode } from "../pipeline-ui";
  import PipelineEditor from "../PipelineEditor.svelte";
  import type { Registry } from "../types";
  import PanelHead from "./PanelHead.svelte";

  let {
    auto = $bindable(false),
    delaySeconds = $bindable(""),
    recaptureMinutes = $bindable(""),
    nodes = $bindable<FlowNode[]>([]),
    edges = $bindable<Edge[]>([]),
    registries = [],
    active = true,
    onsave,
    onreset,
    onuploadregistry,
    onremoveregistry,
  }: {
    auto: boolean;
    delaySeconds: string;
    recaptureMinutes: string;
    nodes: FlowNode[];
    edges: Edge[];
    registries?: Registry[];
    active?: boolean;
    onsave: () => void;
    onreset: () => void;
    onuploadregistry?: (file: File) => void;
    onremoveregistry?: (id: string) => void;
  } = $props();

  const CaptureIcon = icons.capture;
  const PipelineIcon = icons.pipeline;
  const SaveIcon = icons.save;
  const ResetIcon = icons.reset;
</script>

<PanelHead icon={CaptureIcon} title="Automatic capture" split>
  Choose when pages are read, then shape the rules that decide which pages are kept. Manual captures
  always work.
  {#snippet actions()}
    <button class="with-icon" onclick={onsave}>
      <SaveIcon class="icon-sm" aria-hidden="true" /> Save
    </button>
  {/snippet}
</PanelHead>

<div class="panel-body">
  <label class="check switch-row">
    <input type="checkbox" bind:checked={auto} />
    <span>
      <strong>Capture pages automatically when they finish loading</strong>
      <span class="meta">Manual captures always work.</span>
    </span>
  </label>

  <div class="grid-2">
    <label class="field">
      Wait before reading
      <input
        type="number"
        min="0"
        max="15"
        step="1"
        value={delaySeconds}
        oninput={(event) => (delaySeconds = event.currentTarget.value)}
      />
      <span class="hint">Seconds, for client-rendered pages.</span>
    </label>

    <label class="field">
      New encounter after
      <input
        type="number"
        min="0"
        step="10"
        value={recaptureMinutes}
        oninput={(event) => (recaptureMinutes = event.currentTarget.value)}
      />
      <span class="hint">
        Minutes of quiet between visits to the same page. Closer visits form one encounter bucket
        and capture once; 0 means once per browser session. mem2 also dedupes unchanged text.
      </span>
    </label>
  </div>
</div>

<div class="pipeline-section">
  <div class="section-head">
    <div class="section-copy">
      <h2><PipelineIcon class="heading-icon" /> Capture pipeline</h2>
      <p class="meta">
        A graph decides which automatically loaded pages are captured. It starts at <strong
          >Page loaded</strong
        >
        and ends at <strong>Capture</strong> or <strong>Skip</strong>. URL matchers branch on
        <strong>Matched</strong>, so any site can get its own path.
      </p>
    </div>
    <div class="actions section-actions">
      <button class="secondary with-icon" onclick={onreset}>
        <ResetIcon class="icon-sm" aria-hidden="true" /> Reset pipeline
      </button>
    </div>
  </div>

  <PipelineEditor
    bind:nodes
    bind:edges
    {active}
    {registries}
    {onuploadregistry}
    {onremoveregistry}
  />
</div>

<style>
  .panel-body {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .check.switch-row {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    margin: 0;
    padding: 14px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
    color: var(--fg);
  }

  .check.switch-row span {
    display: block;
  }

  .check.switch-row strong {
    font-weight: 600;
  }

  .grid-2 {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 0 18px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    color: var(--dim);
    font-size: 13px;
  }

  .field input {
    margin: 0;
  }

  .pipeline-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-top: 18px;
    border-top: 1px solid var(--line);
  }

  .section-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    flex-wrap: wrap;
  }

  .section-head h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 6px;
    font-size: 18px;
    line-height: 1.25;
  }

  .section-copy {
    flex: 1;
    min-width: 0;
  }

  .section-head p {
    margin: 0;
    line-height: 1.5;
  }

  .section-head :global(.heading-icon) {
    width: 18px;
    height: 18px;
  }

  .section-actions {
    flex: none;
    margin-top: 8px;
  }
</style>
