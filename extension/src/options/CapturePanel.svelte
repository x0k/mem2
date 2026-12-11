<script lang="ts">
  import type { Edge } from "@xyflow/svelte";
  import { Button, Field, PanelHead, Switch } from "mem2-ui";

  import { icons } from "../icons";
  import { m } from "../paraglide/messages.js";
  import type { FlowNode } from "../pipeline-ui";
  import PipelineEditor from "../PipelineEditor.svelte";
  import type { Registry } from "../types";

  // `dirty` covers the capture pipeline plus the auto/delay fields.
  // Registries save immediately and are excluded from it.
  let {
    auto = $bindable(false),
    delaySeconds = $bindable(""),
    recaptureMinutes = $bindable(""),
    nodes = $bindable<FlowNode[]>([]),
    edges = $bindable<Edge[]>([]),
    registries = [],
    active = true,
    dirty = false,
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
    dirty?: boolean;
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

<PanelHead icon={CaptureIcon} title={m.captureopts_title()} headingLevel={1} split>
  {m.captureopts_description()}
  {#snippet actions()}
    <Button variant="primary" size="lg" disabled={!dirty} onclick={onsave}>
      <SaveIcon class="icon-sm" aria-hidden="true" />
      {m.captureopts_save()}
    </Button>
  {/snippet}
</PanelHead>

<div class="panel-body">
  <Switch
    bind:checked={auto}
    title={m.captureopts_auto_switch_title()}
    description={m.captureopts_manual_always_work()}
  />

  <div class="grid-2">
    <Field label={m.captureopts_wait_before_reading()} hint={m.captureopts_wait_hint()}>
      <input
        type="number"
        min="0"
        max="15"
        step="1"
        value={delaySeconds}
        oninput={(event) => (delaySeconds = event.currentTarget.value)}
      />
    </Field>

    <Field label={m.captureopts_new_encounter_after()} hint={m.captureopts_new_encounter_hint()}>
      <input
        type="number"
        min="0"
        step="10"
        value={recaptureMinutes}
        oninput={(event) => (recaptureMinutes = event.currentTarget.value)}
      />
    </Field>
  </div>
</div>

<div class="pipeline-section">
  <div class="section-head">
    <div class="section-copy">
      <h2><PipelineIcon class="heading-icon" /> {m.captureopts_pipeline_heading()}</h2>
      <p class="meta">
        {m.captureopts_pipeline_desc_before()}<strong>Page loaded</strong
        >{m.captureopts_pipeline_desc_middle_ends()}<strong>Capture</strong
        >{m.captureopts_pipeline_desc_middle_or()}<strong>Skip</strong
        >{m.captureopts_pipeline_desc_middle_branch()}<strong>Matched</strong
        >{m.captureopts_pipeline_desc_after()}
      </p>
    </div>
    <div class="actions section-actions">
      <Button variant="secondary" size="lg" onclick={onreset}>
        <ResetIcon class="icon-sm" aria-hidden="true" />
        {m.captureopts_reset_pipeline()}
      </Button>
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

  .grid-2 {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 0 18px;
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
