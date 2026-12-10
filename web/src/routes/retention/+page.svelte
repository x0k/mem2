<script lang="ts">
  import { beforeNavigate, goto } from "$app/navigation";
  import type { Edge } from "@xyflow/svelte";
  import { Alert, Button, Panel } from "mem2-ui";
  import { onMount } from "svelte";

  import { api, failureText, jsonInit } from "#lib/api.ts";
  import ConsolidationEditor from "#lib/components/ConsolidationEditor.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import {
    NODE_GROUPS,
    canonicalPolicy,
    defaultPolicy,
    flowFromPolicy,
    kindLabel,
    newNode,
    normalisePolicy,
    policyFromFlow,
    validatePolicy,
    type FlowNode,
    type Policy,
    type PolicyNode,
  } from "#lib/consolidation.ts";
  import { policyIcons } from "#lib/policy-icons.ts";
  interface PolicyResponse {
    pipeline: Policy;
  }
  const initial = flowFromPolicy(defaultPolicy());
  // SvelteFlow updates the bound arrays in place, so the policy is a plain
  // derivation and only loading or resetting replaces them from outside.
  let nodes = $state.raw<FlowNode[]>(initial.nodes);
  let edges = $state.raw<Edge[]>(initial.edges);
  let pipeline = $derived(normalisePolicy(policyFromFlow(nodes, edges)));
  let errors = $derived(validatePolicy(pipeline));
  let savedCanonical = $state<string | null>(null);
  let editorKey = $state(0);
  // Canonical comparison: insensitive to node/edge array order (each side is
  // sorted by id), unlike JSON.stringify of the raw pipeline.
  const dirty = $derived(savedCanonical !== null && canonicalPolicy(pipeline) !== savedCanonical);
  const isDefault = $derived(
    savedCanonical !== null && savedCanonical === canonicalPolicy(defaultPolicy()),
  );
  let loading = $state(true);
  let saving = $state(false);
  let resetting = $state(false);
  let loadError = $state("");
  let actionError = $state("");
  let status = $state("");
  let menuOpen = $state(false);
  function addNode(kind: PolicyNode["kind"]): void {
    const selected = nodes.find((node) => node.selected);
    const base = selected?.position || nodes[nodes.length - 1]?.position || { x: 0, y: 120 };
    const node = newNode(kind, { x: base.x + 280, y: base.y + 140 });
    nodes = [
      ...nodes.map((entry) => (entry.selected ? { ...entry, selected: false } : entry)),
      {
        id: node.id,
        type: "policy",
        position: node.position,
        ariaLabel: kindLabel(kind),
        data: { node },
        selected: true,
      },
    ];
    if (menuOpen) menuOpen = false;
  }
  function apply(policy: Policy): void {
    const flow = flowFromPolicy(policy);
    nodes = flow.nodes;
    edges = flow.edges;
    savedCanonical = canonicalPolicy(policy);
  }
  $effect(() => {
    if (!menuOpen) return;
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape") menuOpen = false;
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  });
  let allowLeave = false;
  beforeNavigate(async (navigation) => {
    if (allowLeave || !dirty) return;
    const to = navigation.to;
    if (!to || to.route.id === navigation.from?.route.id) return;
    // Leaving the app (closing the tab / navigating to another document):
    // cancel() triggers the native unload confirmation dialog.
    if (navigation.type === "leave") {
      navigation.cancel();
      return;
    }
    navigation.cancel();
    const ok = await askConfirm("You have unsaved policy changes. Leave without saving them?", {
      title: "Unsaved changes",
      confirmLabel: "Leave without saving",
    });
    if (!ok) return;
    allowLeave = true;
    try {
      if (to.route.id === null) {
        // Not a SvelteKit route: goto() would reject, so unload the document.
        window.location.href = to.url.href;
      } else {
        // eslint-disable-next-line svelte/no-navigation-without-resolve -- destination is the intercepted navigation's own URL, not a static route
        await goto(to.url);
      }
    } finally {
      allowLeave = false;
    }
  });
  onMount(async () => {
    try {
      const body = await api<PolicyResponse>("/consolidation");
      apply(body.pipeline);
    } catch (problem) {
      loadError = failureText({ reason: "error", error: problem });
    } finally {
      loading = false;
    }
  });
  async function save(): Promise<void> {
    // SvelteFlow mutates the $state.raw bound arrays in place, so the derived
    // `pipeline`/`errors` may lag the canvas. Recompute from the current
    // arrays at save time rather than trusting the derivation.
    const fresh = normalisePolicy(policyFromFlow(nodes, edges));
    if (validatePolicy(fresh).length) return;
    saving = true;
    actionError = "";
    status = "";
    try {
      const body = await api<PolicyResponse>(
        "/consolidation",
        jsonInit("PUT", { pipeline: fresh }),
      );
      apply(body.pipeline);
      status = "Policy saved. The worker uses it on its next tick.";
    } catch (problem) {
      actionError = failureText({ reason: "error", error: problem });
    } finally {
      saving = false;
    }
  }
  async function reset(): Promise<void> {
    const confirmed = await askConfirm(
      "Drop this policy and return to the automatic rules: pages are held in full and demoted to a pointer once they are seven days old; verbatim captures stay in full as-is.",
      { title: "Reset retention policy", confirmLabel: "Reset policy" },
    );
    if (!confirmed) return;
    resetting = true;
    actionError = "";
    status = "";
    try {
      const body = await api<PolicyResponse>("/consolidation", { method: "DELETE" });
      apply(body.pipeline);
      // Remount so SvelteFlow re-runs fitView for the replaced graph.
      editorKey += 1;
      status = "Back to the automatic rules.";
    } catch (problem) {
      actionError = failureText({ reason: "error", error: problem });
    } finally {
      resetting = false;
    }
  }
</script>

<Panel
  title="Retention"
  description="Every capture starts with its full text. On each review this graph decides whether to keep it, defer it for a later review, settle at a pointer with the URL, title, gist and vectors, or remove the document entirely."
>
  <div class="mb-3 flex flex-wrap items-center gap-2">
    <details class="relative" bind:open={menuOpen}>
      <summary
        class="border-accent/40 bg-accent-soft hover:bg-accent/20 inline-flex cursor-pointer list-none items-center gap-1.5 rounded-md border px-3 py-1.5 text-sm font-medium"
      >
        + Add node
      </summary>
      <div
        class="border-line bg-panel absolute top-[calc(100%+6px)] left-0 z-20 w-max max-w-[calc(100vw-2rem)] min-w-52 columns-1 gap-2 rounded-lg border p-1.5 shadow-2xl sm:w-[21rem] sm:columns-2"
        role="menu"
      >
        {#each NODE_GROUPS as group (group.label)}
          <div class="mb-1 flex break-inside-avoid flex-col gap-0.5">
            <span class="text-muted px-2.5 pt-1.5 text-[10px] font-bold tracking-wider uppercase">
              {group.label}
            </span>
            {#each group.kinds as kind (kind)}
              {const KindIcon = $derived(policyIcons[kind])}
              <button
                type="button"
                role="menuitem"
                class="hover:bg-panel-2 flex items-center gap-2 rounded-md px-2.5 py-2 text-left text-xs font-medium"
                onclick={() => addNode(kind)}
              >
                <KindIcon class="text-accent size-4" aria-hidden="true" />
                <span>{kindLabel(kind)}</span>
              </button>
            {/each}
          </div>
        {/each}
      </div>
    </details>
    <span class="flex-1"></span>
    <span class={errors.length ? "text-err text-sm font-medium" : "text-ok text-sm font-medium"}>
      {errors.length ? `${errors.length} issue${errors.length === 1 ? "" : "s"}` : "Graph ready"}
    </span>
    {#if !isDefault && !loadError}
      <Button onclick={reset} disabled={loading || resetting || saving || !!loadError}>
        {resetting ? "Resetting…" : "Reset to default"}
      </Button>
    {/if}
    <Button
      variant="primary"
      onclick={save}
      disabled={loading || saving || resetting || errors.length > 0 || !dirty}
    >
      {saving ? "Saving…" : "Save policy"}
    </Button>
  </div>
  {#if loadError}
    <Alert variant="error">{loadError}</Alert>
  {:else if loading}
    <p class="text-muted text-sm">Loading policy…</p>
  {:else}
    {#key editorKey}
      <ConsolidationEditor bind:nodes bind:edges />
    {/key}
  {/if}
  {#if actionError}
    <Alert variant="error" class="mt-3">{actionError}</Alert>
  {/if}
  {#if status}
    <Alert variant="success" class="mt-3">{status}</Alert>
  {/if}
</Panel>
<Panel title="How the decision runs">
  <div class="text-muted grid gap-3 text-sm leading-6 md:grid-cols-3">
    <div>
      <h3 class="text-ink mb-1 font-medium">Safety comes first</h3>
      <p>
        The worker never drops text without a gist and never leaves a document invisible at the
        pointer tier. A missing summary or incomplete vectors postpone the decision and retry later.
        The exception is a deliberate Remove document node: wiring a branch to it is the explicit
        decision to forget, so it deletes the whole document — gist and vectors included — with no
        such guard. Verbatim captures have neither by design, so they are settled as-is without
        running the graph; a chunkless record is never demoted or removed by it.
      </p>
    </div>
    <div>
      <h3 class="text-ink mb-1 font-medium">Age is a node</h3>
      <p>
        The default checks age for prose, demoting at seven days. A younger row goes to Defer, which
        keeps the text and runs the graph again later, so age is the retention gate and there is no
        second setting to keep in sync. Visit count is available as another explicit check.
      </p>
    </div>
    <div>
      <h3 class="text-ink mb-1 font-medium">Model nodes are opt-in</h3>
      <p>
        Add a Model review node to ask the decision model. It sees only what the node's input
        setting allows; an unavailable model answers Unsure rather than silently demoting.
      </p>
    </div>
  </div>
</Panel>
