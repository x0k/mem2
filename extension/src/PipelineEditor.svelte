<script lang="ts">
  import {
    Background,
    ConnectionMode,
    Controls,
    SvelteFlow,
    type Connection,
    type Edge,
  } from "@xyflow/svelte";
  import { Button, IconButton } from "mem2-ui";

  import "@xyflow/svelte/style.css";
  import FlowFit from "./FlowFit.svelte";
  import { icons, nodeIcons } from "./icons";
  import { m } from "./paraglide/messages.js";
  import {
    NODE_GROUPS,
    flowEdgeFor,
    handleLabel,
    kindLabel,
    newNode,
    nodeGroupLabel,
    nodeLabel,
    normalisePipeline,
    outputsFor,
    pipelineFromFlow,
    type FlowNode,
  } from "./pipeline-ui";
  import PipelineNode from "./PipelineNode.svelte";
  import {
    GLOBAL_ALLOWLIST_ID,
    GLOBAL_BLOCKLIST_ID,
    isGlobalBlocklist,
    validatePipeline,
  } from "./settings";
  import type { PipelineNode as PipelineNodeModel, Registry } from "./types";

  // The parent owns the graph while it is being edited. SvelteFlow updates
  // `nodes` and `edges` directly (drag, connect, delete); the parent derives the
  // pipeline and validates it. Loading, importing or resetting replaces these
  // arrays, which is the only direction that crosses the component boundary.
  let {
    nodes = $bindable<FlowNode[]>([]),
    edges = $bindable<Edge[]>([]),
    active = true,
    registries = [],
    onuploadregistry,
    onremoveregistry,
  }: {
    nodes?: FlowNode[];
    edges?: Edge[];
    active?: boolean;
    registries?: Registry[];
    onuploadregistry?: (file: File) => void;
    onremoveregistry?: (id: string) => void;
  } = $props();

  const AddIcon = icons.add;
  const DeleteIcon = icons.delete;
  const CloseIcon = icons.close;
  const UploadIcon = icons.upload;

  let addMenu = $state<HTMLDetailsElement>();
  let registryInput = $state<HTMLInputElement>();

  const nodeTypes = { pipeline: PipelineNode };
  const selected = $derived(nodes.find((node) => node.selected) || null);
  const selectedNode = $derived(selected ? selected.data.node : null);
  const pipeline = $derived(normalisePipeline(pipelineFromFlow(nodes, edges)));
  const errors = $derived(validatePipeline(pipeline));

  // Edge labels are translated strings stored on the bound edges (stamped by
  // `flowEdgeFor` when an edge is created), so they cannot follow the locale
  // on their own. Re-stamp them whenever the localized handle labels change;
  // the identity check keeps this from writing on every graph update.
  $effect(() => {
    const relabelled = edges.map((edge) => {
      const source = nodes.find((node) => node.id === edge.source);
      if (!source) return edge;
      const label = handleLabel(source.data.node, edge.sourceHandle ?? "");
      return label === edge.label ? edge : { ...edge, label };
    });
    if (relabelled.some((edge, index) => edge !== edges[index])) edges = relabelled;
  });

  function selectNode(id: string | null): void {
    nodes = nodes.map((node) =>
      Boolean(node.selected) === (node.id === id) ? node : { ...node, selected: node.id === id },
    );
  }

  function updateNode(patch: Partial<PipelineNodeModel>): void {
    if (!selected || !selectedNode) return;
    const id = selected.id;
    // A patch never changes the node's kind; the cast keeps the union member.
    const updated = { ...selectedNode, ...patch } as PipelineNodeModel;
    nodes = nodes.map((node) => (node.id === id ? { ...node, data: { node: updated } } : node));
  }

  function updatePatterns(value: string): void {
    updateNode({ patterns: value.split(/\r?\n/).map((line) => line.trim()) });
  }

  function isGlobalList(node: PipelineNodeModel): boolean {
    return node.id === GLOBAL_BLOCKLIST_ID || node.id === GLOBAL_ALLOWLIST_ID;
  }

  function isPinnedNode(node: PipelineNodeModel): boolean {
    return (
      node.kind === "entry" || node.kind === "capture" || node.kind === "skip" || isGlobalList(node)
    );
  }

  function addNode(kind: PipelineNodeModel["kind"]): void {
    const base = selected?.position || nodes[nodes.length - 1]?.position || { x: 0, y: 120 };
    const node = newNode(kind, { x: base.x + 280, y: base.y + 140 });
    nodes = [
      ...nodes.map((entry) => (entry.selected ? { ...entry, selected: false } : entry)),
      {
        id: node.id,
        type: "pipeline",
        position: node.position,
        data: { node },
        selected: true,
      },
    ];
    if (addMenu) addMenu.open = false;
  }

  function removeSelected(): void {
    const node = selected;
    if (!node || isPinnedNode(node.data.node)) return;
    nodes = nodes.filter((entry) => entry.id !== node.id);
    edges = edges.filter((edge) => edge.source !== node.id && edge.target !== node.id);
  }

  function isValidConnection(connection: Connection | Edge): boolean {
    if (!connection.source || !connection.target) return false;
    if (connection.source === connection.target) return false;
    const source = nodes.find((node) => node.id === connection.source);
    const target = nodes.find((node) => node.id === connection.target);
    if (!source || !target) return false;
    if (target.data.node.kind === "entry") return false;
    if (!connection.sourceHandle) return false;
    if (!outputsFor(source.data.node).some((output) => output.id === connection.sourceHandle)) {
      return false;
    }
    return !edges.some(
      (edge) =>
        edge.source === connection.source && (edge.sourceHandle || "") === connection.sourceHandle,
    );
  }

  // Svelte Flow adds the edge itself before calling `onconnect`, so decorating
  // or rejecting a connection has to happen in `onbeforeconnect`; adding it in
  // `onconnect` would store every edge twice.
  function beforeConnect(connection: Connection): Edge | null {
    if (!isValidConnection(connection)) return null;
    const source = connection.source;
    const target = connection.target;
    const handle = connection.sourceHandle;
    if (!source || !target || !handle) return null;
    const sourceNode = nodes.find((node) => node.id === source);
    if (!sourceNode) return null;
    return flowEdgeFor(
      {
        id: `${source}-${handle}-${target}`,
        source,
        target,
        sourceHandle: handle,
      },
      sourceNode.data.node,
    );
  }

  function onRegistryFile(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files && input.files[0];
    input.value = "";
    if (file && onuploadregistry) onuploadregistry(file);
  }
</script>

{#snippet registryPanel()}
  <div class="site-lists">
    <div class="site-lists-head">
      <strong>{m.pipeline_site_lists()}</strong>
      {#if onuploadregistry}
        <Button variant="ghost" size="sm" onclick={() => registryInput?.click()}>
          <UploadIcon class="icon-sm" aria-hidden="true" />
          {m.pipeline_upload()}
        </Button>
      {/if}
    </div>
    {#if registries.length}
      <ul>
        {#each registries as registry (registry.id)}
          <li>
            <span>
              {m.pipeline_registry_pattern_count({
                name: registry.name,
                count: registry.patterns.length,
              })}
            </span>
            {#if onremoveregistry}
              <IconButton
                size="sm"
                aria-label={m.pipeline_remove_site_list_aria({ name: registry.name })}
                title={m.pipeline_remove_site_list_title()}
                onclick={() => onremoveregistry?.(registry.id)}
              >
                <CloseIcon class="icon-sm" aria-hidden="true" />
              </IconButton>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="hint">{m.pipeline_no_site_lists()}</p>
    {/if}
    <input
      type="file"
      accept="application/json,.json"
      hidden
      bind:this={registryInput}
      onchange={onRegistryFile}
    />
  </div>
{/snippet}

<div class="pipeline-editor">
  <div class="pipeline-toolbar">
    <details class="add-node" bind:this={addMenu}>
      <summary class="primary">
        <AddIcon class="icon-sm" aria-hidden="true" />
        {m.pipeline_add_node()}
      </summary>
      <div class="add-menu" role="menu">
        {#each NODE_GROUPS as group (group.labelKey)}
          <div class="add-group">
            <span class="add-group-label">{nodeGroupLabel(group)}</span>
            {#each group.kinds as kind (kind)}
              {const KindIcon = $derived(nodeIcons[kind])}
              <button type="button" role="menuitem" onclick={() => addNode(kind)}>
                <KindIcon class="menu-icon" aria-hidden="true" />
                <span>{kindLabel(kind)}</span>
              </button>
            {/each}
          </div>
        {/each}
      </div>
    </details>

    <span class="toolbar-spacer"></span>

    <span class="validation {errors.length ? 'err' : 'ok'}">
      {errors.length ? m.pipeline_issues_count({ count: errors.length }) : m.pipeline_ready()}
    </span>
  </div>

  <div class="pipeline-workspace">
    <div class="pipeline-canvas">
      <SvelteFlow
        bind:nodes
        bind:edges
        {nodeTypes}
        minZoom={0.15}
        maxZoom={1.5}
        connectionMode={ConnectionMode.Strict}
        deleteKey="Delete"
        onnodeclick={({ node }) => selectNode(node.id)}
        onpaneclick={() => selectNode(null)}
        onbeforedelete={async ({ nodes: toDelete }) =>
          !toDelete.some((node) => isPinnedNode(node.data.node))}
        onbeforeconnect={beforeConnect}
        {isValidConnection}
      >
        <FlowFit {active} />
        <Background
          gap={20}
          size={1.2}
          bgColor="var(--mem2-canvas)"
          patternColor="var(--mem2-line)"
        />
        <Controls />
      </SvelteFlow>
    </div>

    <aside class="pipeline-config" class:empty={!selectedNode}>
      {#if selectedNode}
        <div class="config-head">
          <div class="config-title">
            <span class="config-kind">{kindLabel(selectedNode.kind)}</span>
            <h3>{nodeLabel(selectedNode)}</h3>
          </div>
          <IconButton
            size="sm"
            aria-label={m.pipeline_close_node_settings()}
            title={m.pipeline_close_node_settings()}
            onclick={() => selectNode(null)}
          >
            <CloseIcon class="icon-sm" aria-hidden="true" />
          </IconButton>
        </div>

        <div class="config-body">
          <label class="field">
            {m.pipeline_label()}
            <input
              type="text"
              value={selectedNode.label || ""}
              placeholder={kindLabel(selectedNode.kind)}
              oninput={(event) => updateNode({ label: event.currentTarget.value })}
            />
          </label>

          {#if selectedNode.kind === "url"}
            {#if isGlobalList(selectedNode)}
              <p class="hint">{m.pipeline_global_list_pinned_hint()}</p>
            {/if}
            <label class="field">
              {m.pipeline_url_patterns()}
              <textarea
                rows="6"
                spellcheck="false"
                placeholder="*://example.com/*&#10;*://*.example.com/*"
                value={(selectedNode.patterns || []).join("\n")}
                oninput={(event) => updatePatterns(event.currentTarget.value)}></textarea>
              <span class="hint">{m.pipeline_url_patterns_hint()}</span>
            </label>
            {#if isGlobalBlocklist(selectedNode)}
              {@render registryPanel()}
            {/if}
          {:else if selectedNode.kind === "quality"}
            <label class="field">
              {m.pipeline_min_chars()}
              <input
                type="number"
                min="0"
                step="100"
                value={selectedNode.minChars}
                oninput={(event) =>
                  updateNode({
                    minChars: Math.max(0, Number(event.currentTarget.value) || 0),
                  })}
              />
              <span class="hint">{m.pipeline_min_chars_hint()}</span>
            </label>
            <label class="field">
              {m.pipeline_min_paragraphs()}
              <input
                type="number"
                min="0"
                step="1"
                value={selectedNode.minParagraphs}
                oninput={(event) =>
                  updateNode({
                    minParagraphs: Math.max(0, Math.round(Number(event.currentTarget.value) || 0)),
                  })}
              />
              <span class="hint">{m.pipeline_min_paragraphs_hint()}</span>
            </label>
            <label class="field">
              {m.pipeline_max_link_density()}
              <input
                type="number"
                min="0"
                max="100"
                step="5"
                value={Math.round(selectedNode.maxLinkDensity * 100)}
                oninput={(event) =>
                  updateNode({
                    maxLinkDensity: Math.min(
                      1,
                      Math.max(0, (Number(event.currentTarget.value) || 0) / 100),
                    ),
                  })}
              />
              <span class="hint">{m.pipeline_max_link_density_hint()}</span>
            </label>
            <p class="hint">
              {m.pipeline_quality_hint()}
            </p>
          {:else if selectedNode.kind === "skip"}
            <label class="field">
              {m.pipeline_skip_reason()}
              <input
                type="text"
                value={selectedNode.reason || ""}
                placeholder={m.pipeline_skip_reason_placeholder()}
                oninput={(event) => updateNode({ reason: event.currentTarget.value })}
              />
              <span class="hint">{m.pipeline_skip_hint()}</span>
            </label>
          {:else if selectedNode.kind === "decision"}
            <label class="field">
              {m.pipeline_decision_prompt()}
              <textarea
                rows="4"
                value={selectedNode.prompt || ""}
                placeholder={m.pipeline_decision_prompt_placeholder()}
                oninput={(event) => updateNode({ prompt: event.currentTarget.value })}></textarea>
              <span class="hint">
                {m.pipeline_decision_prompt_hint()}
              </span>
            </label>
            <p class="hint">
              {m.pipeline_decision_hint()}
            </p>
          {:else if selectedNode.kind === "seen"}
            <p class="hint">
              {m.pipeline_seen_hint()}
            </p>
          {:else if selectedNode.kind === "entry"}
            <p class="hint">
              {m.pipeline_entry_hint()}
            </p>
          {:else if selectedNode.kind === "capture"}
            <p class="hint">{m.pipeline_capture_hint()}</p>
          {/if}
        </div>

        <div class="config-foot">
          {#if !isPinnedNode(selectedNode)}
            <Button variant="danger" size="sm" onclick={removeSelected}>
              <DeleteIcon class="icon-sm" aria-hidden="true" />
              {m.pipeline_delete_node()}
            </Button>
          {/if}
        </div>
      {:else}
        <div class="config-empty">
          <h3>{m.pipeline_node_settings()}</h3>
          <p class="hint">
            {m.pipeline_config_empty_before()}<kbd>{m.pipeline_delete_key()}</kbd
            >{m.pipeline_config_empty_after()}
          </p>
          <div class="legend">
            <span><i class="legend-dot pass"></i> {m.pipeline_legend_pass()}</span>
            <span><i class="legend-dot fail"></i> {m.pipeline_legend_fail()}</span>
          </div>
        </div>
      {/if}
    </aside>
  </div>

  {#if errors.length}
    <ul class="pipeline-errors">
      {#each errors as error, index (index)}
        <li>{error}</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .pipeline-editor {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .pipeline-toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .toolbar-spacer {
    flex: 1;
  }

  .add-node {
    position: relative;
  }

  .add-node summary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 9px 14px;
    border-radius: 7px;
    background: var(--accent);
    color: var(--mem2-on-accent);
    font-weight: 600;
    list-style: none;
    cursor: pointer;
    user-select: none;
  }

  .add-node summary::-webkit-details-marker {
    display: none;
  }

  .add-node[open] summary {
    filter: brightness(1.1);
  }

  .add-menu {
    position: absolute;
    z-index: 20;
    top: calc(100% + 6px);
    left: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: max-content;
    min-width: 200px;
    max-width: min(320px, 80vw);
    padding: 6px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
    box-shadow: 0 14px 40px rgb(0 0 0 / 45%);
  }

  .add-group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .add-group-label {
    padding: 6px 10px 2px;
    color: var(--dim);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .add-menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--fg);
    font-size: 12px;
    font-weight: 500;
    text-align: left;
  }

  .add-menu button:hover {
    background: color-mix(in srgb, var(--accent) 16%, transparent);
  }

  :global(.menu-icon) {
    flex: none;
    width: 15px;
    height: 15px;
    color: var(--accent);
  }

  /* Plain colored text, like the web retention toolbar. Unsaved state is
     carried by the Save button's enabled state, not a separate label. */
  .validation {
    font-size: 13px;
    font-weight: 600;
    color: var(--dim);
  }

  .validation.ok {
    color: var(--ok);
  }

  .validation.err {
    color: var(--err);
  }

  .pipeline-workspace {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 340px;
    gap: 12px;
    align-items: stretch;
  }

  .pipeline-canvas {
    height: clamp(520px, 68vh, 820px);
    border: 1px solid var(--line);
    border-radius: 12px;
    overflow: hidden;
    background: var(--bg);
    --xy-background-color: var(--bg);
    --xy-edge-stroke: var(--accent);
    --xy-edge-stroke-selected: color-mix(in srgb, var(--accent) 65%, var(--fg));
    --xy-connectionline-stroke: var(--accent);
    --xy-selection-background-color: color-mix(in srgb, var(--accent) 12%, transparent);
    --xy-selection-border: 1px dashed var(--accent);
    --xy-attribution-background-color: transparent;
  }

  .pipeline-canvas :global(.svelte-flow__controls) {
    border: 1px solid var(--line);
    border-radius: 8px;
    overflow: hidden;
    box-shadow: 0 4px 14px color-mix(in srgb, var(--fg) 22%, transparent);
  }

  .pipeline-canvas :global(.svelte-flow__controls-button) {
    width: 26px;
    height: 26px;
    padding: 4px;
    border-radius: 0;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
    color: var(--fg);
  }

  .pipeline-canvas :global(.svelte-flow__controls-button:hover) {
    background: var(--panel-2);
  }

  .pipeline-canvas :global(.svelte-flow__attribution) {
    background: transparent;
  }

  .pipeline-canvas :global(.svelte-flow__attribution a) {
    color: var(--dim);
  }

  .pipeline-config {
    display: flex;
    flex-direction: column;
    max-height: clamp(520px, 68vh, 820px);
    border: 1px solid var(--line);
    border-radius: 12px;
    background: var(--panel);
    overflow: hidden;
  }

  .pipeline-config.empty {
    background: linear-gradient(180deg, rgb(122 162 247 / 5%), transparent 40%), var(--panel);
  }

  .config-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--line);
  }

  .config-title {
    min-width: 0;
  }

  .config-kind {
    display: block;
    color: var(--dim);
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
  }

  .config-head h3,
  .config-empty h3 {
    margin: 2px 0 0;
    color: var(--fg);
    font-size: 14px;
  }

  .config-body {
    flex: 1;
    padding: 12px 14px;
    overflow: auto;
  }

  .config-foot {
    padding: 10px 14px;
    border-top: 1px solid var(--line);
  }

  .config-empty {
    padding: 16px 14px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin: 0 0 12px;
    color: var(--dim);
    font-size: 12px;
  }

  .config-body .field:last-child {
    margin-bottom: 0;
  }

  .field input,
  .field textarea {
    width: 100%;
    margin: 0;
    font: inherit;
  }

  .field textarea {
    white-space: pre;
  }

  .site-lists {
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .site-lists-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    color: var(--fg);
    font-size: 12px;
  }

  .site-lists ul {
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
  }

  .site-lists li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    margin-top: 5px;
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 7px;
    color: var(--dim);
    font-size: 11px;
  }

  .site-lists li span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 14px;
    margin-top: 14px;
    color: var(--dim);
    font-size: 11px;
  }

  .legend span {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .legend-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }

  .legend-dot.pass {
    background: var(--ok);
  }

  .legend-dot.fail {
    background: var(--warn);
  }

  .pipeline-errors {
    margin: 0;
    padding: 10px 14px 10px 30px;
    border: 1px solid color-mix(in srgb, var(--err) 35%, var(--line));
    border-radius: 10px;
    background: color-mix(in srgb, var(--err) 8%, var(--panel));
    color: var(--err);
    font-size: 12px;
  }

  @media (max-width: 1000px) {
    .pipeline-workspace {
      grid-template-columns: 1fr;
    }

    .pipeline-config {
      max-height: none;
    }

    .pipeline-canvas {
      height: clamp(420px, 60vh, 640px);
    }
  }
</style>
