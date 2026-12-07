<script lang="ts">
  import { api, failureText, jsonInit } from "../api";
  import { createQuery, createTask } from "../task.svelte";
  import type { TagKind } from "../types";
  import Alert from "./Alert.svelte";
  import Button from "./Button.svelte";
  import Panel from "./Panel.svelte";

  const MAX_KINDS = 8;
  const MIN_VARIANTS = 2;
  const MAX_VARIANTS = 12;
  const MAX_SLUG = 32;
  const MAX_TITLE = 40;
  const MAX_INSTRUCTIONS = 200;
  const MAX_DESCRIPTION = 100;
  const SLUG = /^[a-z0-9_-]+$/;

  let draft = $state<TagKind[]>([]);
  let seeded = $state(false);
  let actionError = $state("");
  let status = $state("");

  const taxonomyQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ kinds: TagKind[] }>("/taxonomy", { signal }),
    initialValue: { kinds: [] as TagKind[] },
    deps: (): [] => [],
    onSuccess: (out) => {
      if (!seeded) {
        draft = clone(out.kinds);
        seeded = true;
      }
    },
  });

  let loading = $derived(taxonomyQuery.isProcessing && !seeded);
  let loadError = $derived(taxonomyQuery.error ? failureText(taxonomyQuery.error) : "");

  const saveTask = createTask({
    execute: (signal: AbortSignal, kinds: TagKind[]) =>
      api<{ kinds: TagKind[] }>("/taxonomy", { ...jsonInit("PUT", { kinds }), signal }),
    onSuccess: (out) => {
      draft = clone(out.kinds);
      seeded = true;
      actionError = "";
      status = "Taxonomy saved. New captures use these kinds and variants.";
    },
    onFailure: (failure) => {
      status = "";
      actionError = failureText(failure);
    },
  });

  let saving = $derived(saveTask.isProcessing);

  function clone(kinds: TagKind[]): TagKind[] {
    return kinds.map((kind) => ({
      ...kind,
      variants: kind.variants.map((variant) => ({ ...variant })),
    }));
  }

  function addKind(): void {
    if (draft.length >= MAX_KINDS) return;
    draft.push({
      kind: "",
      title: "",
      instructions: "",
      required: false,
      variants: [
        { label: "", description: "" },
        { label: "", description: "" },
      ],
    });
    status = "";
  }

  function removeKind(index: number): void {
    if (draft.length <= 1) return;
    draft.splice(index, 1);
    status = "";
  }

  function addVariant(kind: TagKind): void {
    if (kind.variants.length >= MAX_VARIANTS) return;
    kind.variants.push({ label: "", description: "" });
    status = "";
  }

  function removeVariant(kind: TagKind, index: number): void {
    if (kind.variants.length <= MIN_VARIANTS) return;
    kind.variants.splice(index, 1);
    status = "";
  }

  function validate(kinds: TagKind[]): string {
    if (kinds.length < 1 || kinds.length > MAX_KINDS) {
      return `Keep between 1 and ${MAX_KINDS} kinds.`;
    }
    const slugs: string[] = [];
    for (const [index, kind] of kinds.entries()) {
      const number = index + 1;
      const slug = kind.kind.trim().toLowerCase();
      if (!slug) return `Kind ${number} needs a slug.`;
      if (slug.length > MAX_SLUG)
        return `Kind ${number} slug is longer than ${MAX_SLUG} characters.`;
      if (!SLUG.test(slug))
        return `Kind ${number} slug may only contain letters, digits, '-' and '_'.`;
      if (slugs.includes(slug)) return `Kind “${slug}” is repeated.`;
      slugs.push(slug);

      if (!kind.title.trim()) return `Kind ${number} needs a title.`;
      if (kind.title.trim().length > MAX_TITLE) {
        return `Kind ${number} title is longer than ${MAX_TITLE} characters.`;
      }
      if (!kind.instructions.trim()) return `Kind ${number} needs instructions.`;
      if (kind.instructions.trim().length > MAX_INSTRUCTIONS) {
        return `Kind ${number} instructions are longer than ${MAX_INSTRUCTIONS} characters.`;
      }

      if (kind.variants.length < MIN_VARIANTS || kind.variants.length > MAX_VARIANTS) {
        return `Kind ${number} needs between ${MIN_VARIANTS} and ${MAX_VARIANTS} variants.`;
      }
      const labels: string[] = [];
      for (const [variantIndex, variant] of kind.variants.entries()) {
        const position = variantIndex + 1;
        const label = variant.label.trim().toLowerCase();
        if (!label) return `Kind ${number} variant ${position} needs a label.`;
        if (label.length > MAX_SLUG) {
          return `Kind ${number} variant ${position} label is longer than ${MAX_SLUG} characters.`;
        }
        if (!SLUG.test(label)) {
          return `Kind ${number} variant ${position} label may only contain letters, digits, '-' and '_'.`;
        }
        if (labels.includes(label)) return `Kind ${number} variant label “${label}” is repeated.`;
        labels.push(label);
        const description = variant.description.trim() || label;
        if (description.length > MAX_DESCRIPTION) {
          return `Kind ${number} variant ${position} description is longer than ${MAX_DESCRIPTION} characters.`;
        }
      }
    }
    return "";
  }

  function normalize(kinds: TagKind[]): TagKind[] {
    return kinds.map((kind) => ({
      kind: kind.kind.trim().toLowerCase(),
      title: kind.title.trim(),
      instructions: kind.instructions.trim(),
      required: kind.required,
      variants: kind.variants.map((variant) => {
        const label = variant.label.trim().toLowerCase();
        return {
          label,
          description: variant.description.trim() || label,
        };
      }),
    }));
  }

  function save(): void {
    actionError = "";
    status = "";
    const problem = validate(draft);
    if (problem) {
      actionError = problem;
      return;
    }
    saveTask.run(normalize(draft));
  }
</script>

<Panel
  title="Tag kinds"
  description="Each kind is a closed question the tagging worker asks. Variants are the answers it may choose; a required kind must be answered before the document is marked tagged."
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

  {#if loading}
    <p class="text-muted mt-3 text-sm">loading…</p>
  {:else}
    <div class="mt-3 space-y-4">
      {#each draft as kind, index (index)}
        <section class="border-line bg-panel-2 rounded-lg border p-3">
          <div class="flex flex-wrap items-end gap-2">
            <label class="min-w-40 flex-1 text-sm">
              <span class="text-muted mb-1 block">Slug</span>
              <input
                class="field"
                placeholder="topic"
                aria-label={`kind ${index + 1} slug`}
                bind:value={kind.kind}
              />
            </label>
            <label class="min-w-40 flex-1 text-sm">
              <span class="text-muted mb-1 block">Title</span>
              <input
                class="field"
                placeholder="Topic"
                aria-label={`kind ${index + 1} title`}
                bind:value={kind.title}
              />
            </label>
            <label class="text-ink flex items-center gap-2 pb-2 text-sm">
              <input type="checkbox" bind:checked={kind.required} />
              Required
            </label>
            <Button
              size="sm"
              variant="danger"
              onclick={() => removeKind(index)}
              disabled={draft.length <= 1}
            >
              Remove kind
            </Button>
          </div>

          <label class="mt-3 block text-sm">
            <span class="text-muted mb-1 block">Instructions</span>
            <input
              class="field"
              placeholder="What should the model decide?"
              aria-label={`kind ${index + 1} instructions`}
              bind:value={kind.instructions}
            />
          </label>

          <div class="mt-3 space-y-2">
            {#each kind.variants as variant, variantIndex (variantIndex)}
              <div class="grid gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)_auto]">
                <input
                  class="field"
                  placeholder="label"
                  aria-label={`kind ${index + 1} variant ${variantIndex + 1} label`}
                  bind:value={variant.label}
                />
                <input
                  class="field"
                  placeholder="what belongs in this variant"
                  aria-label={`kind ${index + 1} variant ${variantIndex + 1} description`}
                  bind:value={variant.description}
                />
                <Button
                  size="sm"
                  variant="danger"
                  onclick={() => removeVariant(kind, variantIndex)}
                  disabled={kind.variants.length <= MIN_VARIANTS}
                >
                  Remove
                </Button>
              </div>
            {/each}
          </div>

          <div class="mt-2">
            <Button
              size="sm"
              onclick={() => addVariant(kind)}
              disabled={kind.variants.length >= MAX_VARIANTS}
            >
              Add variant
            </Button>
          </div>
        </section>
      {/each}
    </div>

    <div class="mt-3 flex flex-wrap gap-2">
      <Button onclick={addKind} disabled={draft.length >= MAX_KINDS}>Add kind</Button>
      <Button variant="primary" onclick={save} disabled={saving}>
        {saving ? "Saving…" : "Save taxonomy"}
      </Button>
    </div>

    <p class="text-muted mt-3 text-sm">
      Changing a slug or removing a variant does not rewrite existing documents; their tags keep the
      values they were given. Changes apply to future tagging.
    </p>
  {/if}
</Panel>
