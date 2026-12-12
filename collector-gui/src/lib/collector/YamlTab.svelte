<script lang="ts">
  import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
  import { yaml } from "@codemirror/lang-yaml";
  import { syntaxTree } from "@codemirror/language";
  import { linter, lintGutter, type Diagnostic } from "@codemirror/lint";
  import { EditorState } from "@codemirror/state";
  import { EditorView, highlightActiveLine, keymap, lineNumbers } from "@codemirror/view";
  import { Button, Panel, Spinner } from "mem2-ui";
  import { untrack } from "svelte";
  import type { Attachment } from "svelte/attachments";
  import Check from "~icons/lucide/check";
  import Copy from "~icons/lucide/copy";
  import Download from "~icons/lucide/download";

  import { getApp } from "../store.svelte";
  import { configSchema } from "../tauri";
  import BusyLabel from "./BusyLabel.svelte";

  const app = getApp();

  // --- Schema reference -------------------------------------------------
  // Static per binary, so load unconditionally once on mount (no config
  // needed). The parsed schema is an unknown JSON value; rendering walks
  // it defensively with small type guards below.
  type SchemaNode = Record<string, unknown>;

  let schema = $state<unknown>(null);
  let schemaLoading = $state(true);
  let schemaFailed = $state(false);
  let schemaAttempt = $state(0);

  async function loadSchema(attempt: number): Promise<void> {
    schemaLoading = true;
    schemaFailed = false;
    try {
      const result = await configSchema();
      if (attempt !== schemaAttempt) return;
      schema = result;
      schemaLoading = false;
    } catch {
      if (attempt !== schemaAttempt) return;
      schemaFailed = true;
      schemaLoading = false;
    }
  }

  $effect(() => {
    void loadSchema(schemaAttempt);
  });

  function retrySchema(): void {
    schemaAttempt++;
  }

  const schemaRoot = $derived(isSchemaNode(schema) ? schema : null);

  function isSchemaNode(value: unknown): value is SchemaNode {
    return typeof value === "object" && value !== null && !Array.isArray(value);
  }

  // Follow "#/$defs/Name" (or "#/definitions/Name") pointers into the
  // root schema, merging sibling keys from the $ref node (e.g. a local
  // description overrides the target's).
  function resolveSchema(node: SchemaNode, root: SchemaNode | null): SchemaNode {
    const ref = node["$ref"];
    if (typeof ref !== "string" || !root) return node;
    const match = ref.match(/^#\/(?:\$defs|definitions)\/(.+)$/);
    if (!match) return node;
    const defs = root["$defs"] ?? root["definitions"];
    const target = isSchemaNode(defs) ? defs[match[1]] : undefined;
    if (!isSchemaNode(target)) return node;
    const resolved: SchemaNode = { ...target };
    for (const [key, value] of Object.entries(node)) {
      if (key !== "$ref") resolved[key] = value;
    }
    return resolved;
  }

  function requiredList(node: SchemaNode): string[] {
    const required = node["required"];
    return Array.isArray(required) ? required.filter((entry) => typeof entry === "string") : [];
  }

  function schemaTypeLabel(node: SchemaNode): string {
    const type = node["type"];
    if (typeof type === "string") return type;
    if (Array.isArray(type)) return type.filter((entry) => typeof entry === "string").join(" | ");
    if (isSchemaNode(node["properties"])) return "object";
    if ("items" in node) return "array";
    return "";
  }

  // Flattened reference list: depth-first walk producing one entry per
  // field (object-valued fields get their own row, then their children).
  // depth is the nesting level (root fields 0, their children 1, …),
  // capped at 3 like the previous recursive rendering.
  interface SchemaEntry {
    path: string;
    name: string;
    typeLabel: string;
    description: string | undefined;
    required: boolean;
    depth: number;
  }

  function flattenSchemaProps(
    props: Record<string, unknown>,
    required: string[],
    prefix: string,
    depth: number,
    root: SchemaNode,
    out: SchemaEntry[],
  ): void {
    for (const [name, rawSchema] of Object.entries(props)) {
      const node = isSchemaNode(rawSchema) ? resolveSchema(rawSchema, root) : {};
      const path = prefix ? `${prefix}.${name}` : name;
      let typeLabel = schemaTypeLabel(node);
      if ("additionalProperties" in node) {
        const additional = isSchemaNode(node["additionalProperties"])
          ? resolveSchema(node["additionalProperties"], root)
          : null;
        const valueType = additional ? schemaTypeLabel(additional) : "";
        typeLabel = valueType ? `map of ${valueType}` : "map";
      }
      out.push({
        path,
        name,
        typeLabel,
        description: typeof node["description"] === "string" ? node["description"] : undefined,
        required: required.includes(name),
        depth,
      });
      if (depth >= 3) continue;
      const nestedProps = isSchemaNode(node["properties"]) ? node["properties"] : null;
      if (nestedProps) {
        flattenSchemaProps(nestedProps, requiredList(node), path, depth + 1, root, out);
      } else if (isSchemaNode(node["items"])) {
        const itemsNode = resolveSchema(node["items"], root);
        const itemsProps = isSchemaNode(itemsNode["properties"]) ? itemsNode["properties"] : null;
        if (itemsProps) {
          flattenSchemaProps(
            itemsProps,
            requiredList(itemsNode),
            `${path}[]`,
            depth + 1,
            root,
            out,
          );
        }
      }
    }
  }

  const schemaEntries = $derived.by<SchemaEntry[]>(() => {
    if (!schemaRoot) return [];
    const rootNode = resolveSchema(schemaRoot, schemaRoot);
    const props = isSchemaNode(rootNode["properties"]) ? rootNode["properties"] : {};
    const entries: SchemaEntry[] = [];
    flattenSchemaProps(props, requiredList(rootNode), "", 0, schemaRoot, entries);
    return entries;
  });

  let schemaQuery = $state("");
  const filteredSchemaEntries = $derived.by(() => {
    const needle = schemaQuery.trim().toLowerCase();
    if (!needle) return schemaEntries;
    return schemaEntries.filter(
      (entry) =>
        entry.path.toLowerCase().includes(needle) ||
        entry.name.toLowerCase().includes(needle) ||
        (entry.description ?? "").toLowerCase().includes(needle),
    );
  });

  let copiedPath = $state<string | null>(null);
  let copiedPathTimer: ReturnType<typeof setTimeout> | undefined;

  async function copyText(text: string): Promise<boolean> {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      return false;
    }
  }

  async function copyEntryPath(path: string): Promise<void> {
    if (!(await copyText(path))) return;
    copiedPath = path;
    if (copiedPathTimer) clearTimeout(copiedPathTimer);
    copiedPathTimer = setTimeout(() => {
      copiedPath = null;
    }, 1500);
  }

  // --- Editor dirty tracking --------------------------------------------
  // savedText is seeded once from app.yamlText when it first becomes
  // non-empty. A save click snapshots the text into pendingSaveText; the
  // effect below settles it once the store is idle again (adopting the
  // snapshot as saved only when no error was recorded).
  let savedText = $state("");
  let savedInitialized = false;
  let pendingSaveText = $state<string | null>(null);
  let confirmReload = $state(false);
  let copied = $state(false);
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    if (!savedInitialized && app.yamlText) {
      savedInitialized = true;
      savedText = app.yamlText;
    }
    if (pendingSaveText !== null && app.busy === null) {
      if (!app.error) savedText = pendingSaveText;
      pendingSaveText = null;
      confirmReload = false;
    }
  });

  $effect(() => {
    return () => {
      if (copiedTimer) clearTimeout(copiedTimer);
      if (copiedPathTimer) clearTimeout(copiedPathTimer);
    };
  });

  function isYamlDirty(): boolean {
    return savedInitialized && app.yamlText !== savedText;
  }

  function handleReloadClick(): void {
    if (isYamlDirty()) {
      confirmReload = true;
      return;
    }
    app.doReload();
  }

  function confirmReloadDiscard(): void {
    confirmReload = false;
    // Re-seed savedText from the reloaded file text: clearing the guard
    // flag lets the effect above adopt app.yamlText once reload updates
    // it (the effect re-runs on the yamlText change).
    savedInitialized = false;
    app.doReload();
  }

  async function copyYaml(): Promise<void> {
    if (!(await copyText(app.yamlText))) return;
    copied = true;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => {
      copied = false;
    }, 2000);
  }

  function downloadYaml(): void {
    const blob = new Blob([app.yamlText], { type: "text/yaml" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = "mem2-collect.yaml";
    link.click();
    URL.revokeObjectURL(url);
  }

  // --- CodeMirror editor --------------------------------------------------
  // app.yamlText stays the source of truth; the editor is a view onto it.
  // lastSyncedFromStore tracks the last doc text known to originate from
  // the store (initial doc or a store→editor replace-all), so neither
  // direction mistakes the other's writes for user edits (no sync loops).
  let editorView: EditorView | null = null;
  let lastSyncedFromStore = "";

  const editorAttachment: Attachment<HTMLDivElement> = (element) => {
    // untracked: reading app.yamlText to seed the doc must not subscribe
    // the attachment effect, or every store sync would recreate the view.
    const initialText = untrack(() => app.yamlText);
    lastSyncedFromStore = initialText;
    const view = new EditorView({
      parent: element,
      state: EditorState.create({
        doc: initialText,
        extensions: [
          yaml(),
          lineNumbers(),
          highlightActiveLine(),
          history(),
          keymap.of([...defaultKeymap, ...historyKeymap]),
          lintGutter(),
          linter((editorViewState) => {
            const diagnostics: Diagnostic[] = [];
            syntaxTree(editorViewState.state).iterate({
              enter(node) {
                if (node.type.isError) {
                  diagnostics.push({
                    from: node.from,
                    to: node.to,
                    severity: "error",
                    message: "YAML syntax error",
                  });
                }
              },
            });
            return diagnostics;
          }),
          EditorView.updateListener.of((update) => {
            if (!update.docChanged) return;
            const doc = update.state.doc.toString();
            if (doc === lastSyncedFromStore) return;
            lastSyncedFromStore = doc;
            app.yamlText = doc;
          }),
          EditorView.contentAttributes.of({ "aria-label": "mem2-collect.yaml" }),
          EditorView.theme(
            {
              "&": {
                height: "100%",
                backgroundColor: "transparent",
                color: "var(--mem2-ink)",
                fontSize: "12px",
              },
              ".cm-scroller": { height: "100%", overflowY: "auto" },
              // Two-class selectors beat the base theme's light gutter styling.
              ".cm-lineNumbers .cm-gutter": {
                backgroundColor: "transparent",
                color: "var(--mem2-muted)",
                borderRight: "1px solid var(--mem2-line)",
              },
              ".cm-lineNumbers .cm-activeLineGutter": {
                backgroundColor: "var(--mem2-panel-2)",
              },
              ".cm-gutter": {
                backgroundColor: "transparent",
                color: "var(--mem2-muted)",
              },
              ".cm-activeLineGutter": { backgroundColor: "var(--mem2-panel-2)" },
              ".cm-activeLine": { backgroundColor: "var(--mem2-panel-2)" },
              ".cm-selectionBackground": { backgroundColor: "var(--mem2-accent-soft)" },
              "&.cm-focused .cm-selectionBackground": {
                backgroundColor: "var(--mem2-accent-soft)",
              },
              ".cm-cursor": { borderLeftColor: "var(--mem2-accent)" },
            },
            { dark: true },
          ),
        ],
      }),
    });
    editorView = view;
    return () => {
      view.destroy();
      if (editorView === view) editorView = null;
    };
  };

  // Store → editor: external yamlText changes (reload, save-settle
  // refetch) replace the whole doc. lastSyncedFromStore is set before
  // dispatching so the update listener treats it as store-originated.
  $effect(() => {
    const text = app.yamlText;
    const view = editorView;
    if (!view || text === lastSyncedFromStore) return;
    if (text === view.state.doc.toString()) {
      lastSyncedFromStore = text;
      return;
    }
    lastSyncedFromStore = text;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
  });
</script>

{#if !app.config}
  <Panel>
    {#if app.loadFailed}
      <p class="text-err text-sm">Couldn't load the configuration.</p>
      <Button class="mt-2" onclick={() => app.retryLoad()}>Retry</Button>
    {:else}
      <p class="text-muted flex items-center gap-2 text-sm">
        <Spinner /> Loading configuration…
      </p>
    {/if}
  </Panel>
{:else}
  <div class="flex min-h-0 flex-1 gap-4">
    <Panel title="mem2-collect.yaml" class="flex min-h-0 min-w-[380px] flex-1 flex-col">
      <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-3">
        <p class="text-muted text-xs">
          For experts: the whole settings file in one place. Most changes are easier in Sources and
          Settings. Saving here keeps your comments; saving from forms rewrites the file and drops
          comments.
        </p>
        <div
          {@attach editorAttachment}
          aria-label="mem2-collect.yaml"
          class="field min-h-0 flex-1 overflow-hidden p-0 font-mono text-xs"
        ></div>
        <div class="flex flex-wrap items-center gap-2">
          <Button
            variant="primary"
            disabled={app.busy !== null}
            onclick={() => {
              pendingSaveText = app.yamlText;
              app.doSaveYaml();
            }}
          >
            Save file
          </Button>
          {#if confirmReload && isYamlDirty()}
            <Button
              variant="danger-ghost"
              disabled={app.busy !== null}
              onclick={confirmReloadDiscard}>Discard unsaved changes?</Button
            >
            <Button
              variant="ghost"
              disabled={app.busy !== null}
              onclick={() => (confirmReload = false)}>Keep editing</Button
            >
          {:else}
            <Button disabled={app.busy !== null} onclick={handleReloadClick}
              >Reload from disk</Button
            >
          {/if}
          <Button
            variant="ghost"
            size="sm"
            disabled={app.busy !== null}
            onclick={() => void copyYaml()}
          >
            {#if copied}
              <Check class="size-4 shrink-0" aria-hidden="true" />Copied{:else}<Copy
                class="size-4 shrink-0"
                aria-hidden="true"
              />Copy{/if}
          </Button>
          <Button variant="ghost" size="sm" disabled={app.busy !== null} onclick={downloadYaml}>
            <Download class="size-4 shrink-0" aria-hidden="true" />Download
          </Button>
          {#if isYamlDirty()}
            <span class="text-muted text-xs">Unsaved changes</span>
          {/if}
          <BusyLabel />
        </div>
      </div>
    </Panel>

    <Panel
      title="Config reference"
      description="Every setting in mem2-collect.yaml, in plain words."
      class="flex min-h-0 min-w-72 flex-1 flex-col"
    >
      {#if schemaLoading}
        <p class="text-muted flex items-center gap-2 text-sm">
          <Spinner /> Loading…
        </p>
      {:else if schemaFailed || !schemaRoot}
        <p class="text-muted text-sm">Couldn't load the schema reference.</p>
        <Button variant="secondary" size="sm" class="mt-2" onclick={retrySchema}>Retry</Button>
      {:else}
        <div class="flex min-h-0 flex-1 flex-col">
          <input
            type="search"
            class="field mb-2 w-full shrink-0"
            placeholder="Find a setting…"
            aria-label="Find a setting"
            bind:value={schemaQuery}
          />
          <div class="min-h-0 flex-1 overflow-y-auto">
            {#if filteredSchemaEntries.length === 0}
              <p class="text-muted text-sm">No settings match.</p>
            {:else}
              {#each filteredSchemaEntries as entry (entry.path)}
                <button
                  type="button"
                  class="group hover:bg-panel-2/60 w-full rounded px-1.5 py-1 text-left"
                  title={`Copy "${entry.path}"`}
                  onclick={() => void copyEntryPath(entry.path)}
                >
                  <span class="block" style={`padding-left: ${entry.depth * 12}px`}>
                    <span class="flex flex-wrap items-baseline gap-x-2">
                      <span class="text-ink font-mono text-xs font-medium">{entry.path}</span>
                      <span
                        class="text-muted ml-auto flex items-center gap-1 text-xs"
                        aria-live="polite"
                      >
                        {#if copiedPath === entry.path}
                          <Check class="size-3.5" aria-hidden="true" />Copied
                        {:else}
                          <Copy
                            class="size-3.5 opacity-0 transition-opacity group-focus-within:opacity-70 group-hover:opacity-70"
                            aria-hidden="true"
                          />
                        {/if}
                      </span>
                      {#if entry.typeLabel}
                        <span class="text-muted text-xs">{entry.typeLabel}</span>
                      {/if}
                      {#if entry.required}
                        <span class="text-muted text-[10px]">required</span>
                      {/if}
                      {#if copiedPath === entry.path}
                        <Check class="text-accent size-3.5 shrink-0" aria-hidden="true" />
                      {/if}
                    </span>
                    {#if entry.description}
                      <span class="text-muted mt-0.5 block text-xs leading-5"
                        >{entry.description}</span
                      >
                    {/if}
                  </span>
                </button>
              {/each}
            {/if}
          </div>
        </div>
      {/if}
    </Panel>
  </div>
{/if}
