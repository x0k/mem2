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

  import {
    CATEGORY_KINDS,
    SOURCE_TYPES,
    categoryKindDef,
    flowEdgeFor,
    inputLabel,
    kindLabel,
    nodeLabel,
    normalisePolicy,
    outputsFor,
    policyFromFlow,
    validatePolicy,
    type FlowNode,
    type ModelInput,
    type PolicyNode,
    type AgeBasis,
    type SettleTo,
  } from "#lib/consolidation.ts";
  import { m } from "#lib/paraglide/messages.js";

  import ConsolidationNode from "./ConsolidationNode.svelte";
  // The parent owns the graph while it is being edited. SvelteFlow updates the
  // bound arrays directly; loading or resetting replaces them from outside.
  let {
    nodes = $bindable<FlowNode[]>([]),
    edges = $bindable<Edge[]>([]),
  }: {
    nodes?: FlowNode[];
    edges?: Edge[];
  } = $props();
  const nodeTypes = { policy: ConsolidationNode };
  const selected = $derived(nodes.find((node) => node.selected) || null);
  const selectedNode = $derived(selected ? selected.data.node : null);
  const pipeline = $derived(normalisePolicy(policyFromFlow(nodes, edges)));
  const errors = $derived(validatePolicy(pipeline));
  function selectNode(id: string | null): void {
    nodes = nodes.map((node) =>
      Boolean(node.selected) === (node.id === id) ? node : { ...node, selected: node.id === id },
    );
  }
  function updateNode(patch: Partial<PolicyNode>): void {
    if (!selected || !selectedNode) return;
    const id = selected.id;
    // A patch never changes the node's kind; the cast keeps the union member.
    const updated = { ...selectedNode, ...patch } as PolicyNode;
    nodes = nodes.map((node) =>
      node.id === id ? { ...node, data: { ...node.data, node: updated } } : node,
    );
  }
  // Number fields delay write-back while empty/invalid: writing 0 on clear
  // would snap the input back and flash validation errors. The previous
  // value stays in the graph until a non-empty number parses, and the input
  // keeps its (uncontrolled-by-us, unchanged) text in the meantime.
  function updateNumber(value: string, patch: (parsed: number) => Partial<PolicyNode>): void {
    if (!value.trim()) return;
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed)) return;
    updateNode(patch(parsed));
  }
  function updateVisits(value: string): void {
    updateNumber(value, (visits) => ({ visits }));
  }
  function updateAgeDays(value: string): void {
    updateNumber(value, (ageDays) => ({ ageDays }));
  }
  function updateDeferDays(value: string): void {
    updateNumber(value, (deferDays) => ({ deferDays }));
  }
  function updateDomains(value: string): void {
    updateNode({ domains: value.split(/\r?\n/).map((line) => line.trim()) });
  }
  function updatePaths(value: string): void {
    updateNode({ paths: value.split(/\r?\n/).map((line) => line.trim()) });
  }
  function updateMinChars(value: string): void {
    updateNumber(value, (minChars) => ({ minChars }));
  }
  function updateMinParagraphs(value: string): void {
    updateNumber(value, (minParagraphs) => ({ minParagraphs }));
  }
  function updateMaxLinkDensity(value: string): void {
    updateNumber(value, (maxLinkDensity) => ({ maxLinkDensity }));
  }
  function toggleSource(type: string): void {
    if (!selectedNode || selectedNode.kind !== "source") return;
    const current = selectedNode.sourceTypes ?? [];
    updateNode({
      sourceTypes: current.includes(type)
        ? current.filter((entry) => entry !== type)
        : [...current, type],
    });
  }
  function toggleCategoryLabel(label: string): void {
    if (!selectedNode || selectedNode.kind !== "category") return;
    const current = selectedNode.categoryLabels ?? [];
    updateNode({
      categoryLabels: current.includes(label)
        ? current.filter((entry) => entry !== label)
        : [...current, label],
    });
  }
  function isPinnedNode(node: PolicyNode): boolean {
    return node.kind === "entry";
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
  function beforeConnect(connection: Connection): Edge | null {
    if (!isValidConnection(connection)) return null;
    const { source, target, sourceHandle } = connection;
    if (!source || !target || !sourceHandle) return null;
    const sourceNode = nodes.find((node) => node.id === source);
    if (!sourceNode) return null;
    return flowEdgeFor(
      { id: `${source}-${sourceHandle}-${target}`, source, target, sourceHandle },
      sourceNode.data.node,
    );
  }
</script>

<div class="flex flex-col gap-2.5">
  <div class="grid gap-3 lg:grid-cols-[minmax(0,1fr)_320px]">
    <div class="policy-canvas">
      <SvelteFlow
        bind:nodes
        bind:edges
        {nodeTypes}
        minZoom={0.15}
        maxZoom={1.5}
        fitView
        fitViewOptions={{ padding: 0.2, maxZoom: 1 }}
        connectionMode={ConnectionMode.Strict}
        deleteKey="Delete"
        onnodeclick={({ node }) => selectNode(node.id)}
        onpaneclick={() => selectNode(null)}
        onbeforedelete={async ({ nodes: toDelete }) =>
          !toDelete.some((node) => isPinnedNode(node.data.node))}
        onbeforeconnect={beforeConnect}
        {isValidConnection}
      >
        <Background
          gap={20}
          size={1.2}
          bgColor="var(--mem2-canvas)"
          patternColor="var(--mem2-line)"
        />
        <Controls />
      </SvelteFlow>
    </div>
    <aside
      class="border-line bg-panel flex max-h-[600px] flex-col overflow-hidden rounded-xl border"
    >
      {#if selectedNode}
        <div class="border-line flex items-start justify-between gap-2 border-b p-3">
          <div class="min-w-0">
            <span class="text-muted block text-[10px] font-semibold tracking-wider uppercase">
              {kindLabel(selectedNode.kind)}
            </span>
            <h3 class="mt-0.5 text-sm font-semibold">{nodeLabel(selectedNode)}</h3>
          </div>
          <IconButton
            size="sm"
            aria-label={m.policy_close_settings()}
            onclick={() => selectNode(null)}>×</IconButton
          >
        </div>
        <div class="flex-1 space-y-3 overflow-y-auto p-3">
          {#if selectedNode.kind !== "entry"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_label()}</span>
              <input
                type="text"
                class="field mt-1"
                value={selectedNode.label || ""}
                placeholder={kindLabel(selectedNode.kind)}
                oninput={(event) => updateNode({ label: event.currentTarget.value })}
              />
            </label>
          {/if}
          {#if selectedNode.kind === "domain"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_domains()}</span>
              <textarea
                class="field mt-1 font-mono"
                rows="6"
                spellcheck="false"
                placeholder="docs.rs&#10;news.ycombinator.com"
                value={(selectedNode.domains ?? []).join("\n")}
                oninput={(event) => updateDomains(event.currentTarget.value)}></textarea>
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_domains()}
              </span>
            </label>
          {:else if selectedNode.kind === "url"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_url_parts()}</span>
              <textarea
                class="field mt-1 font-mono"
                rows="6"
                spellcheck="false"
                placeholder="/blog/&#10;changelog"
                value={(selectedNode.paths ?? []).join("\n")}
                oninput={(event) => updatePaths(event.currentTarget.value)}></textarea>
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_url_parts()}
              </span>
            </label>
          {:else if selectedNode.kind === "source"}
            <div class="text-xs">
              <span class="text-muted">{m.policy_field_source_types()}</span>
              <div class="mt-1.5 grid gap-1.5">
                {#each SOURCE_TYPES as type (type)}
                  <label
                    class="border-line bg-canvas flex items-center gap-2 rounded-md border px-2.5 py-1.5"
                  >
                    <input
                      type="checkbox"
                      checked={(selectedNode.sourceTypes ?? []).includes(type)}
                      onchange={() => toggleSource(type)}
                    />
                    <span class="font-mono">{type}</span>
                  </label>
                {/each}
              </div>
            </div>
          {:else if selectedNode.kind === "category"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_categorize_by()}</span>
              <select
                class="field mt-1"
                value={selectedNode.categoryKind ?? "durability"}
                onchange={(event) =>
                  updateNode({
                    categoryKind: event.currentTarget.value,
                    categoryLabels: [],
                  })}
              >
                {#each CATEGORY_KINDS as def (def.kind)}
                  <option value={def.kind}>{def.label}</option>
                {/each}
              </select>
            </label>
            <div class="text-xs">
              <span class="text-muted">{m.policy_field_category_labels()}</span>
              <div class="mt-1.5 grid gap-1.5">
                {#each categoryKindDef(selectedNode.categoryKind ?? "durability")?.variants ?? [] as label (label)}
                  <label
                    class="border-line bg-canvas flex items-center gap-2 rounded-md border px-2.5 py-1.5"
                  >
                    <input
                      type="checkbox"
                      checked={(selectedNode.categoryLabels ?? []).includes(label)}
                      onchange={() => toggleCategoryLabel(label)}
                    />
                    <span class="font-mono">{label}</span>
                  </label>
                {/each}
              </div>
              <span class="text-muted mt-1 block text-[11px] leading-5">
                {m.policy_hint_category()}
              </span>
            </div>
          {:else if selectedNode.kind === "readability"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_min_chars()}</span>
              <input
                type="number"
                min="0"
                step="1"
                class="field mt-1"
                value={selectedNode.minChars ?? 0}
                oninput={(event) => updateMinChars(event.currentTarget.value)}
              />
              <span class="text-muted mt-1 block text-[11px]">{m.policy_hint_min_chars()}</span>
            </label>
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_min_paragraphs()}</span>
              <input
                type="number"
                min="0"
                step="1"
                class="field mt-1"
                value={selectedNode.minParagraphs ?? 2}
                oninput={(event) => updateMinParagraphs(event.currentTarget.value)}
              />
            </label>
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_max_link_density()}</span>
              <input
                type="number"
                min="0"
                max="100"
                step="1"
                class="field mt-1"
                value={selectedNode.maxLinkDensity ?? 55}
                oninput={(event) => updateMaxLinkDensity(event.currentTarget.value)}
              />
            </label>
            <p class="text-muted text-[11px] leading-5">
              {m.policy_hint_readability()}
            </p>
          {:else if selectedNode.kind === "visits"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_min_captures()}</span>
              <input
                type="number"
                min="1"
                step="1"
                class="field mt-1"
                value={selectedNode.visits ?? 2}
                oninput={(event) => updateVisits(event.currentTarget.value)}
              />
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_min_captures()}
              </span>
            </label>
          {:else if selectedNode.kind === "age"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_measure_from()}</span>
              <select
                class="field mt-1"
                value={selectedNode.ageSince ?? "last_capture"}
                onchange={(event) =>
                  updateNode({ ageSince: event.currentTarget.value as AgeBasis })}
              >
                <option value="last_capture">{m.policy_option_last_capture()}</option>
                <option value="first_capture">{m.policy_option_first_capture()}</option>
              </select>
            </label>
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_min_age_days()}</span>
              <input
                type="number"
                min="1"
                step="1"
                class="field mt-1"
                value={selectedNode.ageDays ?? 7}
                oninput={(event) => updateAgeDays(event.currentTarget.value)}
              />
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_min_age()}
              </span>
            </label>
          {:else if selectedNode.kind === "defer"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_defer_days()}</span>
              <input
                type="number"
                min="1"
                step="1"
                class="field mt-1"
                value={selectedNode.deferDays ?? 7}
                oninput={(event) => updateDeferDays(event.currentTarget.value)}
              />
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_recheck()}
              </span>
            </label>
          {:else if selectedNode.kind === "model"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_model_sees()}</span>
              <select
                class="field mt-1"
                value={selectedNode.input ?? "gist"}
                onchange={(event) => updateNode({ input: event.currentTarget.value as ModelInput })}
              >
                <option value="metadata">{m.policy_option_input_metadata()}</option>
                <option value="gist">{m.policy_option_input_gist()}</option>
                <option value="excerpt">{m.policy_option_input_excerpt()}</option>
              </select>
              <span class="text-muted mt-1 block text-[11px]">
                {inputLabel(selectedNode.input)}
              </span>
            </label>
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_prompt()}</span>
              <textarea
                class="field mt-1"
                rows="4"
                value={selectedNode.prompt || ""}
                placeholder={m.policy_prompt_placeholder()}
                oninput={(event) => updateNode({ prompt: event.currentTarget.value })}></textarea>
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_prompt()}
              </span>
            </label>
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_model_id()}</span>
              <input
                type="text"
                class="field mt-1 font-mono"
                value={selectedNode.model || ""}
                placeholder={m.policy_model_placeholder()}
                oninput={(event) => updateNode({ model: event.currentTarget.value })}
              />
              <span class="text-muted mt-1 block text-[11px]">
                {m.policy_hint_model_id()}
              </span>
            </label>
            <p class="text-muted text-[11px] leading-5">
              {m.policy_hint_model_note()}
            </p>
          {:else if selectedNode.kind === "entry"}
            <p class="text-muted text-xs leading-5">
              {m.policy_note_entry()}
            </p>
          {:else if selectedNode.kind === "settle"}
            <label class="block text-xs">
              <span class="text-muted">{m.policy_field_settle_at()}</span>
              <select
                class="field mt-1"
                value={selectedNode.settleTo ?? "semantic"}
                onchange={(event) =>
                  updateNode({ settleTo: event.currentTarget.value as SettleTo })}
              >
                <option value="semantic">{m.policy_option_settle_semantic()}</option>
                <option value="stub">{m.policy_option_settle_stub()}</option>
              </select>
            </label>
            {#if (selectedNode.settleTo ?? "semantic") === "stub"}
              <p class="text-muted text-xs leading-5">
                {m.policy_note_settle_stub()}
              </p>
            {:else}
              <p class="text-muted text-xs leading-5">
                {m.policy_note_settle_semantic()}
              </p>
            {/if}
          {:else if selectedNode.kind === "remove"}
            <p class="text-xs leading-5">
              <span class="text-err font-medium">{m.policy_note_remove_title()}</span>
              <span class="text-muted">
                {m.policy_note_remove_body()}
              </span>
            </p>
          {/if}
        </div>
        {#if !isPinnedNode(selectedNode)}
          <div class="border-line border-t p-3">
            <Button variant="danger" size="sm" onclick={removeSelected}
              >{m.policy_delete_node()}</Button
            >
          </div>
        {/if}
      {:else}
        <div class="p-4">
          <h3 class="text-sm font-semibold">{m.policy_settings_title()}</h3>
          <p class="text-muted mt-1 text-xs leading-5">
            {m.policy_settings_hint()}
          </p>
          <div class="text-muted mt-3 space-y-1 text-[11px]">
            <div><span class="text-ok">●</span> {m.policy_legend_matches_keep()}</div>
            <div><span class="text-warn">●</span> {m.policy_legend_otherwise_demote()}</div>
            <div><span class="text-accent">●</span> {m.policy_legend_unsure_entry()}</div>
          </div>
        </div>
      {/if}
    </aside>
  </div>
  {#if errors.length}
    <ul class="border-err/30 bg-err/5 text-err space-y-1 rounded-lg border p-3 text-xs">
      {#each errors as error, index (index)}
        <li>{error}</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .policy-canvas {
    height: clamp(520px, 68vh, 760px);
    border: 1px solid var(--mem2-line);
    border-radius: 12px;
    overflow: hidden;
    background: var(--mem2-canvas);
    --xy-background-color: var(--mem2-canvas);
    --xy-edge-stroke: var(--mem2-accent);
    --xy-edge-stroke-selected: color-mix(in srgb, var(--mem2-accent) 65%, var(--mem2-ink));
    --xy-connectionline-stroke: var(--mem2-accent);
    --xy-selection-background-color: color-mix(in srgb, var(--mem2-accent) 12%, transparent);
    --xy-selection-border: 1px dashed var(--mem2-accent);
    --xy-attribution-background-color: transparent;
  }
  .policy-canvas :global(.svelte-flow__controls) {
    border: 1px solid var(--mem2-line);
    border-radius: 8px;
    overflow: hidden;
    box-shadow: 0 4px 14px color-mix(in srgb, var(--mem2-ink) 22%, transparent);
  }
  .policy-canvas :global(.svelte-flow__controls-button) {
    width: 26px;
    height: 26px;
    padding: 4px;
    border-radius: 0;
    border-bottom: 1px solid var(--mem2-line);
    background: var(--mem2-panel-2);
    color: var(--mem2-ink);
  }
  .policy-canvas :global(.svelte-flow__controls-button:hover) {
    background: var(--mem2-line);
  }
  .policy-canvas :global(.svelte-flow__attribution) {
    background: transparent;
  }
  .policy-canvas :global(.svelte-flow__attribution a) {
    color: var(--mem2-faint);
  }
</style>
