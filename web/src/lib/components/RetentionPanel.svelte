<script lang="ts">
  import { api, failureText, jsonInit } from "../api";
  import { createQuery, createTask } from "../task.svelte";
  import { RETENTION_TIERS } from "../tiers";
  import type {
    DocumentFilters,
    RetentionReport,
    RetentionRule,
    RetentionRuleDraft,
    RetentionTier,
    TagCount,
    TagMode,
  } from "../types";
  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";
  import RemoveButton from "./RemoveButton.svelte";
  import TagFilter from "./TagFilter.svelte";

  const MAX_RULES = 100;
  const MAX_NAME = 200;
  const MAX_DAYS = 36_500;
  const MAX_TAGS = 64;
  const MAX_STEPS = RETENTION_TIERS.length;
  const DEFAULT_DAYS: Record<RetentionTier, number> = {
    archived: 90,
    semantic: 365,
    stub: 730,
  };

  /** One age→tier step. Each step is one rule on the server. */
  interface StepDraft {
    key: number;
    id?: string;
    after_days: number;
    target_tier: RetentionTier;
  }

  /** One filter shared by every step in the card. */
  interface PolicyDraft {
    key: number;
    name: string;
    enabled: boolean;
    source_type: string;
    domain: string;
    tags: string[];
    tag_mode: TagMode;
    /** Filters this card does not expose, kept verbatim when saved. */
    preserved: DocumentFilters;
    steps: StepDraft[];
  }

  /// Labels from the list field, which is an array on stored rules or a
  /// comma-separated string from the wire, deduped and normalised.
  function ruleTags(filters: DocumentFilters): string[] {
    const listed = Array.isArray(filters.tags)
      ? filters.tags
      : filters.tags
        ? filters.tags.split(",")
        : [];
    return Array.from(
      new Set(listed.map((label) => label.trim().toLowerCase()).filter((label) => label !== "")),
    );
  }

  /// Filters hidden from the card are carried through unchanged. Captured-date
  /// bounds are included here even though the editor no longer sets them, so an
  /// API-created rule does not silently widen when it is saved in the UI.
  function preservedFilters(filters: DocumentFilters): DocumentFilters {
    const out: DocumentFilters = {};
    if (filters.since) out.since = filters.since;
    if (filters.until) out.until = filters.until;
    if (filters.external_id) out.external_id = filters.external_id;
    if (filters.url) out.url = filters.url;
    return out;
  }

  function stepName(policy: PolicyDraft, step: StepDraft): string {
    const suffix = ` · ${step.after_days}d → ${step.target_tier}`;
    const base = policy.name.trim().slice(0, Math.max(0, MAX_NAME - suffix.length));
    return `${base}${suffix}`;
  }

  function baseName(name: string): string {
    return name.replace(/ · \d+d → (?:archived|semantic|stub)$/, "").trim() || name;
  }

  /// Rules that differ only in age/tier belong to one card; the filter and the
  /// enabled flag are what define the policy.
  function signature(rule: RetentionRule): string {
    const preserved = preservedFilters(rule.filters);
    return JSON.stringify([
      rule.enabled,
      (rule.filters.source_type ?? "").trim().toLowerCase(),
      (rule.filters.domain ?? "").trim().toLowerCase(),
      ruleTags(rule.filters).sort(),
      rule.filters.tag_mode ?? "any",
      Object.entries(preserved).sort(),
    ]);
  }

  let nextKey = 0;

  let draft = $state<PolicyDraft[]>([]);
  let seeded = $state(false);
  let actionError = $state("");
  let status = $state("");
  let report = $state<RetentionReport | null>(null);

  const rulesQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ rules: RetentionRule[] }>("/api/retention", { signal }),
    initialValue: { rules: [] as RetentionRule[] },
    deps: (): [] => [],
    onSuccess: (out) => {
      if (!seeded) {
        draft = toPolicies(out.rules);
        seeded = true;
      }
    },
  });

  let loading = $derived(rulesQuery.isProcessing && !seeded);
  let loadError = $derived(rulesQuery.error ? failureText(rulesQuery.error) : "");

  const tagsQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ tags: TagCount[] }>("/tags", { signal }),
    initialValue: { tags: [] as TagCount[] },
    deps: (): [] => [],
  });

  let knownTags = $derived(tagsQuery.current.tags);

  const saveTask = createTask({
    execute: (signal: AbortSignal, rules: RetentionRuleDraft[]) =>
      api<{ rules: RetentionRule[] }>("/api/retention", {
        ...jsonInit("PUT", { rules }),
        signal,
      }),
    onSuccess: (out) => {
      draft = toPolicies(out.rules);
      seeded = true;
      report = null;
      actionError = "";
      status = "Retention policies saved. The background worker applies them on its next pass.";
    },
    onFailure: (failure) => {
      status = "";
      actionError = failureText(failure);
    },
  });

  const applyTask = createTask({
    execute: (signal: AbortSignal, dryRun: boolean) =>
      api<RetentionReport>(`/api/retention/apply?dry_run=${dryRun ? 1 : 0}`, {
        method: "POST",
        signal,
      }),
    onSuccess: (out) => {
      report = out;
      actionError = "";
      status = out.dry_run
        ? "Dry run complete. Nothing was written."
        : "Retention applied. Matching memories were moved.";
    },
    onFailure: (failure) => {
      report = null;
      status = "";
      actionError = failureText(failure);
    },
    // Walking a large archive can take longer than the default task timeout.
    timeoutMs: 120_000,
  });

  let saving = $derived(saveTask.isProcessing);
  let applying = $derived(applyTask.isProcessing);
  let busy = $derived(saving || applying);
  let totalSteps = $derived(draft.reduce((sum, policy) => sum + policy.steps.length, 0));

  function toPolicies(rules: RetentionRule[]): PolicyDraft[] {
    const byFilter: Record<string, PolicyDraft> = {};
    const out: PolicyDraft[] = [];
    for (const rule of rules) {
      const key = signature(rule);
      let policy = byFilter[key];
      if (!policy) {
        policy = {
          key: nextKey++,
          name: baseName(rule.name),
          enabled: rule.enabled,
          source_type: rule.filters.source_type ?? "",
          domain: rule.filters.domain ?? "",
          tags: ruleTags(rule.filters),
          tag_mode: rule.filters.tag_mode ?? "any",
          preserved: preservedFilters(rule.filters),
          steps: [],
        };
        byFilter[key] = policy;
        out.push(policy);
      }
      policy.steps.push({
        key: nextKey++,
        id: rule.id,
        after_days: rule.after_days,
        target_tier: rule.target_tier,
      });
    }
    for (const policy of out) {
      policy.steps.sort((a, b) => a.after_days - b.after_days);
    }
    return out;
  }

  function addPolicy(): void {
    if (draft.length >= MAX_RULES || totalSteps >= MAX_RULES) return;
    draft.push({
      key: nextKey++,
      name: "",
      enabled: true,
      source_type: "",
      domain: "",
      tags: [],
      tag_mode: "any",
      preserved: {},
      steps: [{ key: nextKey++, after_days: DEFAULT_DAYS.archived, target_tier: "archived" }],
    });
    status = "";
    report = null;
  }

  function removePolicy(index: number): void {
    draft.splice(index, 1);
    status = "";
    report = null;
  }

  function addStep(policy: PolicyDraft): void {
    if (policy.steps.length >= MAX_STEPS) return;
    const usedTiers = policy.steps.map((step) => step.target_tier);
    const tier = RETENTION_TIERS.find((info) => !usedTiers.includes(info.tier));
    if (!tier) return;
    const usedDays = policy.steps.map((step) => step.after_days);
    let days = DEFAULT_DAYS[tier.tier];
    while (usedDays.includes(days) && days < MAX_DAYS) days += 1;
    policy.steps.push({ key: nextKey++, after_days: days, target_tier: tier.tier });
    policy.steps.sort((a, b) => a.after_days - b.after_days);
  }

  function removeStep(policy: PolicyDraft, index: number): void {
    if (policy.steps.length <= 1) return;
    policy.steps.splice(index, 1);
  }

  function validate(policies: PolicyDraft[]): string {
    const rules = policies.reduce((sum, policy) => sum + policy.steps.length, 0);
    if (rules > MAX_RULES) return `Keep at most ${MAX_RULES} age steps in total.`;

    const names: string[] = [];
    for (const [index, policy] of policies.entries()) {
      const number = index + 1;
      const name = policy.name.trim();
      if (!name) return `Policy ${number} needs a name.`;
      if (Array.from(name).length > MAX_NAME) {
        return `Policy ${number} name is longer than ${MAX_NAME} characters.`;
      }
      const key = name.toLowerCase();
      if (names.includes(key)) {
        return `Policy name “${name}” is repeated; names must be unique case-insensitively.`;
      }
      names.push(key);

      if (policy.tags.length > MAX_TAGS) {
        return `Policy “${name}” can match at most ${MAX_TAGS} tag labels.`;
      }
      if (policy.steps.length === 0) {
        return `Policy “${name}” needs at least one age step.`;
      }

      const days: number[] = [];
      const tiers: string[] = [];
      for (const step of policy.steps) {
        if (
          !Number.isInteger(step.after_days) ||
          step.after_days < 0 ||
          step.after_days > MAX_DAYS
        ) {
          return `Policy “${name}” needs an after-days value between 0 and ${MAX_DAYS}.`;
        }
        if (days.includes(step.after_days)) {
          return `Policy “${name}” has more than one step after ${step.after_days} days.`;
        }
        days.push(step.after_days);
        if (tiers.includes(step.target_tier)) {
          return `Policy “${name}” targets ${step.target_tier} more than once.`;
        }
        tiers.push(step.target_tier);
        if (!RETENTION_TIERS.some((tier) => tier.tier === step.target_tier)) {
          return `Policy “${name}” must target archived, semantic or stub.`;
        }
      }
    }
    return "";
  }

  function toPayload(policy: PolicyDraft): RetentionRuleDraft[] {
    const filters: DocumentFilters = { ...policy.preserved };
    if (policy.source_type.trim()) filters.source_type = policy.source_type.trim();
    if (policy.domain.trim()) filters.domain = policy.domain.trim();
    const tags = Array.from(
      new Set(policy.tags.map((label) => label.trim().toLowerCase()).filter(Boolean)),
    );
    if (tags.length > 0) {
      filters.tags = tags;
      filters.tag_mode = policy.tag_mode;
    }
    return policy.steps.map((step) => ({
      ...(step.id ? { id: step.id } : {}),
      name: stepName(policy, step),
      after_days: step.after_days,
      target_tier: step.target_tier,
      filters: { ...filters },
      enabled: policy.enabled,
    }));
  }

  function save(): void {
    actionError = "";
    status = "";
    report = null;
    const problem = validate(draft);
    if (problem) {
      actionError = problem;
      return;
    }
    saveTask.run(draft.flatMap(toPayload));
  }

  function apply(dryRun: boolean): void {
    actionError = "";
    status = "";
    report = null;
    applyTask.run(dryRun);
  }
</script>

<Panel
  title="Age-based retention"
  description="Each policy pairs one filter with an age ladder. A matching memory moves to the next tier when it reaches each age. Moves are forward-only: archived text can be restored, while semantic and stub cannot. The background worker applies saved rules periodically; dry run previews the matches without writing anything, and Apply now runs the saved rules immediately."
>
  {#if loadError}
    <div class="mt-3"><Alert variant="error">{loadError}</Alert></div>
  {/if}
  {#if actionError}
    <div class="mt-3"><Alert variant="error">{actionError}</Alert></div>
  {/if}
  {#if status}
    <div class="mt-3"><Alert variant="success">{status}</Alert></div>
  {/if}
  {#if report}
    <div class="border-line bg-panel-2 mt-3 rounded-lg border p-3 text-sm">
      <p>
        <span class="font-medium">{report.dry_run ? "Dry run" : "Applied"}</span>
        · matched {report.matched}
        · {report.dry_run ? "would move" : "moved"}
        {report.moved}
        · skipped {report.skipped}
      </p>
      {#if report.rules.some((rule) => rule.errors.length > 0)}
        <ul class="text-err mt-2 space-y-1">
          {#each report.rules as rule (rule.id)}
            {#if rule.errors.length > 0}
              <li>
                <span class="font-medium">{rule.name}:</span>
                {rule.errors.join("; ")}
              </li>
            {/if}
          {/each}
        </ul>
      {/if}
    </div>
  {/if}

  {#if loading}
    <p class="text-muted mt-3 text-sm">loading…</p>
  {:else}
    {#if draft.length === 0}
      <p class="text-muted mt-3 text-sm">
        No retention policies yet. Add one to start moving older memories to a smaller tier.
      </p>
    {/if}

    <div class="mt-3 flex flex-wrap gap-2">
      <Button
        onclick={addPolicy}
        disabled={draft.length >= MAX_RULES || totalSteps >= MAX_RULES || busy}
      >
        Add policy
      </Button>
      <Button variant="primary" onclick={save} disabled={busy}>
        {saving ? "Saving…" : "Save policies"}
      </Button>
      <Button onclick={() => apply(true)} disabled={busy}>
        {applying ? "Working…" : "Dry run"}
      </Button>
      <Button onclick={() => apply(false)} disabled={busy}>
        {applying ? "Working…" : "Apply now"}
      </Button>
    </div>

    <p class="text-muted mt-3 text-sm">
      {draft.length}
      {draft.length === 1 ? "policy" : "policies"} · {totalSteps} of {MAX_RULES} age steps. Dry run and
      Apply now use the saved rules, so save your edits first. A memory is skipped when its embeddings
      are incomplete, because moving it would make it unfindable.
    </p>
  {/if}
</Panel>

{#if !loading && draft.length > 0}
  <div class="space-y-3">
    {#each draft as policy, index (policy.key)}
      <section class="card">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <span class="text-muted text-xs font-medium">Policy {index + 1}</span>
          <div class="flex flex-wrap items-center gap-3">
            <label class="text-ink flex items-center gap-2 text-sm">
              <input type="checkbox" bind:checked={policy.enabled} />
              Enabled
            </label>
            <RemoveButton
              label="Remove policy"
              onclick={() => removePolicy(index)}
              disabled={busy}
            />
          </div>
        </div>

        <div class="mt-3 grid gap-2 sm:grid-cols-2">
          <label class="text-muted space-y-1 text-xs sm:col-span-2">
            <span>Name</span>
            <input
              class="field"
              placeholder="archive old reference"
              aria-label={`policy ${index + 1} name`}
              bind:value={policy.name}
            />
          </label>
          <label class="text-muted space-y-1 text-xs">
            <span>Source type</span>
            <select
              class="field-sm w-full"
              aria-label={`policy ${index + 1} source type`}
              bind:value={policy.source_type}
            >
              <option value="">any</option>
              <option value="note">note</option>
              <option value="web">web</option>
              <option value="video">video</option>
              <option value="document">document</option>
              <option value="other">other</option>
            </select>
          </label>
          <label class="text-muted space-y-1 text-xs">
            <span>Domain</span>
            <input
              class="field-sm w-full"
              placeholder="example.org"
              aria-label={`policy ${index + 1} domain`}
              bind:value={policy.domain}
            />
          </label>
        </div>

        <div class="mt-3">
          <TagFilter
            tags={knownTags}
            bind:selected={policy.tags}
            bind:mode={policy.tag_mode}
            label={`Policy ${index + 1} tags`}
            id={`policy-${policy.key}-tags`}
          />
        </div>

        <div class="border-line mt-4 border-t pt-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <span class="text-muted text-xs font-medium">Age ladder</span>
            <Button
              size="sm"
              onclick={() => addStep(policy)}
              disabled={policy.steps.length >= MAX_STEPS || busy}
            >
              Add step
            </Button>
          </div>

          <div class="mt-2 space-y-2">
            {#each policy.steps as step, stepIndex (step.key)}
              <div class="grid items-end gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
                <label class="text-muted space-y-1 text-xs">
                  <span>After days</span>
                  <input
                    type="number"
                    min="0"
                    max={MAX_DAYS}
                    class="field"
                    aria-label={`policy ${index + 1} step ${stepIndex + 1} after days`}
                    bind:value={step.after_days}
                  />
                </label>
                <label class="text-muted space-y-1 text-xs">
                  <span>Move to</span>
                  <select
                    class="field"
                    aria-label={`policy ${index + 1} step ${stepIndex + 1} target tier`}
                    bind:value={step.target_tier}
                  >
                    {#each RETENTION_TIERS as tier (tier.tier)}
                      <option value={tier.tier}>{tier.label} — {tier.description}</option>
                    {/each}
                  </select>
                </label>
                <RemoveButton
                  align="field"
                  label="Remove step"
                  onclick={() => removeStep(policy, stepIndex)}
                  disabled={policy.steps.length <= 1 || busy}
                />
              </div>
            {/each}
          </div>
        </div>
      </section>
    {/each}
  </div>
{/if}
