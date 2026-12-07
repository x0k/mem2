<script lang="ts">
  import {
    Background,
    ConnectionMode,
    Controls,
    SvelteFlow,
    type Connection,
    type Edge,
  } from "@xyflow/svelte";
  import "@xyflow/svelte/style.css";
  import PipelineNode from "./PipelineNode.svelte";
  import FlowFit from "./FlowFit.svelte";
  import { validatePipeline } from "./settings";
  import type {
    PipelineNode as PipelineNodeModel,
    Registry,
    SwitchCase,
  } from "./types";
  import { icons, nodeIcons } from "./icons";
  import {
    NODE_KINDS,
    flowEdgeFor,
    handleLabel,
    kindLabel,
    newNode,
    nodeDoesNothing,
    nodeLabel,
    normalisePipeline,
    outputsFor,
    pipelineFromFlow,
    type FlowNode,
  } from "./pipeline-ui";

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
  const UpIcon = icons.up;
  const DownIcon = icons.down;

  let addMenu = $state<HTMLDetailsElement>();
  let registryInput = $state<HTMLInputElement>();

  const nodeTypes = { pipeline: PipelineNode };
  const selected = $derived(nodes.find((node) => node.selected) || null);
  const selectedNode = $derived(selected ? selected.data.node : null);
  const pipeline = $derived(normalisePipeline(pipelineFromFlow(nodes, edges)));
  const errors = $derived(validatePipeline(pipeline));
  const noopCount = $derived(
    nodes.filter((node) => nodeDoesNothing(node.data.node)).length,
  );

  function selectNode(id: string | null): void {
    nodes = nodes.map((node) =>
      Boolean(node.selected) === (node.id === id)
        ? node
        : { ...node, selected: node.id === id },
    );
  }

  function updateNode(patch: Partial<PipelineNodeModel>): void {
    if (!selected || !selectedNode) return;
    const id = selected.id;
    const updated: PipelineNodeModel = { ...selectedNode, ...patch };
    nodes = nodes.map((node) =>
      node.id === id ? { ...node, data: { node: updated } } : node,
    );
    // Case names double as output labels, so keep the edges in sync while the
    // inspector is edited instead of waiting for a reload.
    if (patch.cases) {
      edges = edges.map((edge) =>
        edge.source === id
          ? { ...edge, label: handleLabel(updated, edge.sourceHandle || "") }
          : edge,
      );
    }
  }

  function updatePatterns(
    field: "patterns" | "allowPatterns",
    value: string,
  ): void {
    updateNode({
      [field]: value.split(/\r?\n/).map((line) => line.trim()),
    } as Partial<PipelineNodeModel>);
  }

  function addCase(): void {
    if (!selectedNode) return;
    const cases: SwitchCase[] = [
      ...(selectedNode.cases || []),
      { id: crypto.randomUUID().slice(0, 8), patterns: [] },
    ];
    updateNode({ cases });
  }

  function updateCase(id: string, patch: Partial<SwitchCase>): void {
    if (!selectedNode) return;
    updateNode({
      cases: (selectedNode.cases || []).map((entry) =>
        entry.id === id ? { ...entry, ...patch } : entry,
      ),
    });
  }

  function updateCasePatterns(id: string, value: string): void {
    updateCase(id, {
      patterns: value.split(/\r?\n/).map((line) => line.trim()),
    });
  }

  function removeCase(id: string): void {
    if (!selected || !selectedNode) return;
    const source = selected.id;
    updateNode({
      cases: (selectedNode.cases || []).filter((entry) => entry.id !== id),
    });
    edges = edges.filter(
      (edge) =>
        !(edge.source === source && (edge.sourceHandle || "") === `case-${id}`),
    );
  }

  function moveCase(id: string, direction: -1 | 1): void {
    if (!selectedNode) return;
    const cases = [...(selectedNode.cases || [])];
    const index = cases.findIndex((entry) => entry.id === id);
    const target = index + direction;
    if (index < 0 || target < 0 || target >= cases.length) return;
    [cases[index], cases[target]] = [cases[target], cases[index]];
    updateNode({ cases });
  }

  function addNode(kind: PipelineNodeModel["kind"]): void {
    const base = selected?.position ||
      nodes[nodes.length - 1]?.position || { x: 0, y: 120 };
    const node = newNode(kind, { x: base.x + 280, y: base.y + 140 });
    nodes = [
      ...nodes.map((entry) =>
        entry.selected ? { ...entry, selected: false } : entry,
      ),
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
    if (!node || node.data.node.kind === "entry") return;
    nodes = nodes.filter((entry) => entry.id !== node.id);
    edges = edges.filter(
      (edge) => edge.source !== node.id && edge.target !== node.id,
    );
  }

  function isValidConnection(connection: Connection | Edge): boolean {
    if (!connection.source || !connection.target) return false;
    if (connection.source === connection.target) return false;
    const source = nodes.find((node) => node.id === connection.source);
    const target = nodes.find((node) => node.id === connection.target);
    if (!source || !target) return false;
    if (target.data.node.kind === "entry") return false;
    if (!connection.sourceHandle) return false;
    if (
      !outputsFor(source.data.node).some(
        (output) => output.id === connection.sourceHandle,
      )
    ) {
      return false;
    }
    return !edges.some(
      (edge) =>
        edge.source === connection.source &&
        (edge.sourceHandle || "") === connection.sourceHandle,
    );
  }

  function connect(connection: Connection): void {
    if (!isValidConnection(connection)) return;
    const source = connection.source as string;
    const target = connection.target as string;
    const handle = connection.sourceHandle as string;
    const sourceNode = nodes.find((node) => node.id === source);
    if (!sourceNode) return;
    edges = [
      ...edges,
      flowEdgeFor(
        {
          id: `${source}-${handle}-${target}`,
          source,
          target,
          sourceHandle: handle,
        },
        sourceNode.data.node,
      ),
    ];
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
      <strong>Site lists</strong>
      {#if onuploadregistry}
        <button
          type="button"
          class="link-button with-icon"
          onclick={() => registryInput?.click()}
        >
          <UploadIcon class="icon-sm" aria-hidden="true" /> Upload</button
        >
      {/if}
    </div>
    {#if registries.length}
      <ul>
        {#each registries as registry (registry.id)}
          <li>
            <span>
              {registry.name} · {registry.patterns.length} pattern{registry.patterns
                .length === 1
                ? ""
                : "s"}
            </span>
            {#if onremoveregistry}
              <button
                type="button"
                class="icon-button tiny"
                aria-label={`Remove ${registry.name}`}
                title="Remove this site list"
                onclick={() => onremoveregistry?.(registry.id)}
              >
                <CloseIcon class="icon-sm" aria-hidden="true" />
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="hint">
        No site lists uploaded. They are optional; a Site list node uses them to
        skip whole groups of sites.
      </p>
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
        <AddIcon class="icon-sm" aria-hidden="true" /> Add node
      </summary>
      <div class="add-menu" role="menu">
        {#each NODE_KINDS as kind (kind)}
          {@const KindIcon = nodeIcons[kind]}
          <button
            type="button"
            role="menuitem"
            onclick={() => addNode(kind)}
          >
            <KindIcon class="menu-icon" aria-hidden="true" />
            <span>{kindLabel(kind)}</span>
          </button>
        {/each}
      </div>
    </details>

    <span class="toolbar-spacer"></span>

    <span class="validation {errors.length ? 'err' : 'ok'}">
      <span class="validation-dot" aria-hidden="true"></span>
      {errors.length
        ? `${errors.length} issue${errors.length === 1 ? "" : "s"}`
        : "Pipeline ready"}
    </span>
  </div>

  {#if noopCount}
    <p class="pipeline-warning">
      {noopCount} node{noopCount === 1 ? "" : "s"} cannot change the outcome
      yet — add a rule or remove {noopCount === 1 ? "it" : "them"}.
    </p>
  {/if}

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
          !toDelete.some((node) => node.data.node.kind === "entry")}
        onconnect={connect}
        isValidConnection={isValidConnection}
      >
        <FlowFit {active} />
        <Background gap={20} size={1.2} bgColor="#0f1318" patternColor="#2b3747" />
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
          <button
            type="button"
            class="icon-button"
            aria-label="Close node settings"
            title="Close node settings"
            onclick={() => selectNode(null)}
          >
            <CloseIcon class="icon-sm" aria-hidden="true" />
          </button>
        </div>

        <div class="config-body">
          <label class="field">
            Label
            <input
              type="text"
              value={selectedNode.label || ""}
              placeholder={kindLabel(selectedNode.kind)}
              oninput={(event) => updateNode({ label: event.currentTarget.value })}
            />
          </label>

          {#if selectedNode.kind === "url"}
            <label class="field">
              Action
              <select
                value={selectedNode.action || "block"}
                onchange={(event) =>
                  updateNode({
                    action:
                      event.currentTarget.value === "allow" ? "allow" : "block",
                  })}
              >
                <option value="block">Skip matching pages</option>
                <option value="allow">Only continue for matching pages</option>
              </select>
            </label>
            <label class="field">
              URL patterns
              <textarea
                rows="6"
                spellcheck="false"
                placeholder="*://example.com/*&#10;*://*.example.com/*"
                value={(selectedNode.patterns || []).join("\n")}
                oninput={(event) =>
                  updatePatterns("patterns", event.currentTarget.value)}
              ></textarea>
              <span class="hint">
                One URLPattern per line. An empty allow list fails every page;
                an empty block list does nothing.
              </span>
            </label>
          {:else if selectedNode.kind === "switch"}
            <div class="case-list">
              {#each selectedNode.cases || [] as entry, index (entry.id)}
                <div class="case-card">
                  <div class="case-head">
                    <span class="case-index">Case {index + 1}</span>
                    <div class="case-controls">
                      <button
                        type="button"
                        class="icon-button tiny"
                        aria-label={`Move case ${index + 1} up`}
                        title="Move up"
                        disabled={index === 0}
                        onclick={() => moveCase(entry.id, -1)}
                      >
                        <UpIcon class="icon-sm" aria-hidden="true" />
                      </button>
                      <button
                        type="button"
                        class="icon-button tiny"
                        aria-label={`Move case ${index + 1} down`}
                        title="Move down"
                        disabled={index === (selectedNode.cases || []).length - 1}
                        onclick={() => moveCase(entry.id, 1)}
                      >
                        <DownIcon class="icon-sm" aria-hidden="true" />
                      </button>
                      <button
                        type="button"
                        class="icon-button tiny"
                        aria-label={`Remove case ${index + 1}`}
                        title="Remove case"
                        onclick={() => removeCase(entry.id)}
                      >
                        <CloseIcon class="icon-sm" aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                  <label class="field">
                    Name
                    <input
                      type="text"
                      value={entry.label || ""}
                      placeholder={`Case ${index + 1}`}
                      oninput={(event) =>
                        updateCase(entry.id, {
                          label: event.currentTarget.value,
                        })}
                    />
                  </label>
                  <label class="field">
                    URL patterns
                    <textarea
                      rows="3"
                      spellcheck="false"
                      placeholder="*://*.youtube.com/*"
                      value={entry.patterns.join("\n")}
                      oninput={(event) =>
                        updateCasePatterns(entry.id, event.currentTarget.value)}
                    ></textarea>
                  </label>
                </div>
              {/each}
              <button type="button" class="secondary" onclick={addCase}>
                <AddIcon class="icon-sm" aria-hidden="true" /> Add case
              </button>
              <p class="hint">
                The first matching case wins. Pages that match no case follow
                <strong>Other</strong>. Connect each case output; an unconnected
                case skips the page.
              </p>
            </div>
          {:else if selectedNode.kind === "registry"}
            <label class="field">
              Override patterns
              <textarea
                rows="4"
                spellcheck="false"
                placeholder="*://example.com/*"
                value={(selectedNode.allowPatterns || []).join("\n")}
                oninput={(event) =>
                  updatePatterns("allowPatterns", event.currentTarget.value)}
              ></textarea>
              <span class="hint">
                Pages matching an uploaded site list are skipped unless they
                also match one of these patterns.
              </span>
            </label>
            {@render registryPanel()}
          {:else if selectedNode.kind === "min-chars" || selectedNode.kind === "quality"}
            <label class="field">
              Minimum characters
              <input
                type="number"
                min="0"
                step="100"
                value={selectedNode.minChars ?? 500}
                oninput={(event) =>
                  updateNode({
                    minChars: Math.max(
                      0,
                      Number(event.currentTarget.value) || 0,
                    ),
                  })}
              />
              <span class="hint">0 disables the length check.</span>
            </label>
            {#if selectedNode.kind === "quality"}
              <p class="hint">
                Readability also rejects link-heavy pages, login forms and pages
                with no article-like text.
              </p>
            {/if}
          {:else if selectedNode.kind === "skip"}
            <label class="field">
              Skip reason
              <input
                type="text"
                value={selectedNode.reason || ""}
                placeholder="why this page was skipped"
                oninput={(event) =>
                  updateNode({ reason: event.currentTarget.value })}
              />
            </label>
          {:else if selectedNode.kind === "decision"}
            <p class="hint">
              Sends the URL, title and readability numbers to the server for a
              keep, skip or unsure answer. Only pages that reach this node are
              sent.
            </p>
          {:else if selectedNode.kind === "youtube"}
            <p class="hint">
              Passes video pages and fails channel, playlist, home and search
              pages. Use a Site switch before it to keep other sites on their
              own branch.
            </p>
          {:else if selectedNode.kind === "seen"}
            <p class="hint">
              Fails pages captured within the recapture window. The skip is
              silent and is not written to the skip log.
            </p>
          {:else if selectedNode.kind === "entry"}
            <p class="hint">
              The graph starts here when a page finishes loading. There is
              exactly one entry node.
            </p>
          {:else if selectedNode.kind === "capture"}
            <p class="hint">Reaching this node saves the page to mem2.</p>
          {/if}
        </div>

        <div class="config-foot">
          {#if selectedNode.kind !== "entry"}
            <button type="button" class="danger" onclick={removeSelected}>
              <DeleteIcon class="icon-sm" aria-hidden="true" /> Delete node
            </button>
          {/if}
        </div>
      {:else}
        <div class="config-empty">
          <h3>Node settings</h3>
          <p class="hint">
            Select a node to edit it. Drag from an output dot to connect two
            nodes. <kbd>Delete</kbd> removes a selected node.
          </p>
          <div class="legend">
            <span><i class="legend-dot pass"></i> Pass / Keep</span>
            <span><i class="legend-dot fail"></i> Fail / Skip</span>
            <span><i class="legend-dot route"></i> Switch route</span>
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
    color: #10131a;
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
    display: grid;
    grid-template-columns: repeat(2, minmax(150px, 1fr));
    gap: 2px;
    width: max-content;
    max-width: min(420px, 80vw);
    padding: 6px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
    box-shadow: 0 14px 40px rgb(0 0 0 / 45%);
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

  .validation {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 9px;
    border: 1px solid var(--line);
    border-radius: 999px;
    color: var(--dim);
    font-size: 11px;
    font-weight: 600;
  }

  .validation-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--dim);
  }

  .validation.ok {
    border-color: #2e5c37;
    color: var(--ok);
  }

  .validation.ok .validation-dot {
    background: var(--ok);
  }

  .validation.err {
    border-color: #5c2e2e;
    color: var(--err);
  }

  .validation.err .validation-dot {
    background: var(--err);
  }

  .pipeline-warning {
    margin: 0;
    padding: 7px 10px;
    border: 1px dashed #5c4a2e;
    border-radius: 8px;
    background: color-mix(in srgb, #e0b45c 8%, transparent);
    color: #e0b45c;
    font-size: 12px;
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
    background: #0f1318;
    --xy-background-color: #0f1318;
    --xy-edge-stroke: #60a5fa;
    --xy-edge-stroke-selected: #93c5fd;
    --xy-connectionline-stroke: #60a5fa;
    --xy-selection-background-color: rgb(96 165 250 / 12%);
    --xy-selection-border: 1px dashed #60a5fa;
    --xy-attribution-background-color: transparent;
  }

  .pipeline-canvas :global(.svelte-flow__controls) {
    border: 1px solid var(--line);
    border-radius: 8px;
    overflow: hidden;
    box-shadow: 0 4px 14px rgb(0 0 0 / 35%);
  }

  .pipeline-canvas :global(.svelte-flow__controls-button) {
    width: 26px;
    height: 26px;
    padding: 4px;
    border-radius: 0;
    border-bottom: 1px solid var(--line);
    background: #1b2129;
    color: #cbd5e1;
  }

  .pipeline-canvas :global(.svelte-flow__controls-button:hover) {
    background: #252d38;
  }

  .pipeline-canvas :global(.svelte-flow__attribution) {
    background: transparent;
  }

  .pipeline-canvas :global(.svelte-flow__attribution a) {
    color: #475569;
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
    background:
      linear-gradient(180deg, rgb(122 162 247 / 5%), transparent 40%),
      var(--panel);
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

  .icon-button {
    flex: none;
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: transparent;
    color: var(--dim);
    font-size: 13px;
    font-weight: 400;
  }

  .icon-button:hover {
    background: color-mix(in srgb, var(--err) 14%, transparent);
    color: var(--err);
  }

  .icon-button.tiny {
    width: 22px;
    height: 22px;
    font-size: 10px;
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
  .field select,
  .field textarea {
    width: 100%;
    margin: 0;
    font: inherit;
  }

  .field textarea {
    white-space: pre;
  }

  .field select {
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: #151a21;
    color: var(--fg);
  }

  .case-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .case-card {
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: #151a21;
  }

  .case-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 8px;
  }

  .case-index {
    color: var(--accent);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.05em;
    text-transform: uppercase;
  }

  .case-controls {
    display: flex;
    gap: 4px;
  }

  .icon-button:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .case-card .field:last-child {
    margin-bottom: 0;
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
    background: #60a5fa;
  }

  .legend-dot.pass {
    background: #4ade80;
  }

  .legend-dot.fail {
    background: #fbbf24;
  }

  .legend-dot.route {
    background: #22d3ee;
  }

  .danger {
    border: 1px solid #5c2e2e;
    background: transparent;
    color: var(--err);
  }

  .danger:hover {
    background: color-mix(in srgb, var(--err) 12%, transparent);
  }

  .pipeline-errors {
    margin: 0;
    padding: 10px 14px 10px 30px;
    border: 1px solid #5c2e2e;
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
