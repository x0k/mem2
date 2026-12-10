<script lang="ts">
  import { beforeNavigate, goto } from "$app/navigation";
  import type { Edge } from "@xyflow/svelte";
  import { onMount } from "svelte";

  import { api, failureText, jsonInit } from "#lib/api.ts";
  import Alert from "#lib/components/Alert.svelte";
  import Button from "#lib/components/Button.svelte";
  import ConsolidationEditor from "#lib/components/ConsolidationEditor.svelte";
  import Panel from "#lib/components/Panel.svelte";
  import { askConfirm } from "#lib/confirm.svelte.ts";
  import {
    canonicalPolicy,
    defaultPolicy,
    flowFromPolicy,
    normalisePolicy,
    policyFromFlow,
    validatePolicy,
    type FlowNode,
    type Policy,
  } from "#lib/consolidation.ts";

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
  let savedJson = $state<string | null>(null);
  let savedCanonical = $state<string | null>(null);
  const dirty = $derived(savedJson !== null && JSON.stringify(pipeline) !== savedJson);
  const isDefault = $derived(
    savedCanonical !== null && savedCanonical === canonicalPolicy(defaultPolicy()),
  );

  let loading = $state(true);
  let saving = $state(false);
  let resetting = $state(false);
  let loadError = $state("");
  let actionError = $state("");
  let status = $state("");

  function apply(policy: Policy): void {
    const flow = flowFromPolicy(policy);
    nodes = flow.nodes;
    edges = flow.edges;
    savedJson = JSON.stringify(normalisePolicy(policy));
    savedCanonical = canonicalPolicy(policy);
  }

  $effect(() => {
    if (!dirty) return;
    const handler = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", handler);
    return () => {
      window.removeEventListener("beforeunload", handler);
    };
  });

  let allowLeave = false;
  beforeNavigate(async (navigation) => {
    if (allowLeave || !dirty) return;
    const to = navigation.to;
    if (!to || to.route.id === navigation.from?.route.id) return;
    navigation.cancel();
    const ok = await askConfirm("You have unsaved policy changes. Leave without saving them?", {
      title: "Unsaved changes",
      confirmLabel: "Leave without saving",
    });
    if (!ok) return;
    allowLeave = true;
    // eslint-disable-next-line svelte/no-navigation-without-resolve -- destination is the intercepted navigation's own URL, not a static route
    await goto(to.url);
    allowLeave = false;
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
    if (errors.length) return;
    saving = true;
    actionError = "";
    status = "";
    try {
      const body = await api<PolicyResponse>("/consolidation", jsonInit("PUT", { pipeline }));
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
      "Drop this policy and return to the automatic rules: verbatim captures are held in full, and other pages are demoted to a pointer once they are seven days old.",
      { title: "Reset retention policy", confirmLabel: "Reset policy" },
    );
    if (!confirmed) return;
    resetting = true;
    actionError = "";
    status = "";
    try {
      const body = await api<PolicyResponse>("/consolidation", { method: "DELETE" });
      apply(body.pipeline);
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
  description="Every capture starts with its full text. On each review this graph decides whether to keep it, defer it for a later review, or settle at a pointer with the URL, title, gist and vectors."
>
  <div class="mb-3 flex flex-wrap items-center gap-2">
    <span
      class={[
        "rounded-full border px-2.5 py-1 text-[11px] font-semibold",
        !isDefault ? "border-accent/40 bg-accent-soft text-ink" : "border-line text-muted",
      ].join(" ")}
      title={!isDefault
        ? "Your saved graph is stored on the server and is the one being applied."
        : "The saved graph is the automatic default: verbatim captures are held in full, and other pages are demoted to a pointer once they are seven days old."}
    >
      {isDefault ? "Using automatic rules" : "Using your saved rules"}
    </span>
    {#if dirty}
      <span
        class="border-warn/40 text-warn rounded-full border px-2.5 py-1 text-[11px] font-semibold"
      >
        Unsaved changes
      </span>
    {/if}
    <span class="flex-1"></span>
    {#if !isDefault}
      <Button onclick={reset} disabled={loading || resetting || saving}>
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
    <ConsolidationEditor bind:nodes bind:edges />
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
        Verbatim captures have neither by design, so the graph routes them through its Verbatim
        check; a chunkless record is never demoted.
      </p>
    </div>
    <div>
      <h3 class="text-ink mb-1 font-medium">Age is a node</h3>
      <p>
        The default holds a verbatim capture and checks age for prose, demoting at seven days. A
        younger row goes to Defer, which keeps the text and runs the graph again later, so age is
        the retention gate and there is no second setting to keep in sync. Visit count is available
        as another explicit check.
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
