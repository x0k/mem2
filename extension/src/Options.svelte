<script lang="ts">
  import { onMount } from "svelte";
  import {
    DEFAULT_SETTINGS,
    defaultPipeline,
    getSettings,
    parsePipeline,
    saveSettings,
    validatePipeline,
  } from "./settings";
  import {
    MAX_REGISTRY_BYTES,
    parseStoredRegistry,
    readRegistries,
    registryFromFile,
    saveRegistries,
  } from "./policy";
  import PipelineEditor from "./PipelineEditor.svelte";
  import {
    flowFromPipeline,
    normalisePipeline,
    pipelineFromFlow,
    type FlowNode,
  } from "./pipeline-ui";
  import type { Edge } from "@xyflow/svelte";
  import type { Registry, Settings } from "./types";

  let version = $state("");
  let statusText = $state("");
  let statusKind = $state("");

  let server = $state(DEFAULT_SETTINGS.serverUrl);
  let apiKey = $state("");
  let auto = $state(DEFAULT_SETTINGS.autoCapture);
  // A remote plain-http server would send the API key and every captured page
  // in clear text. Loopback http is the documented local setup and is fine.
  let insecureHint = $derived.by(() => {
    let url: URL;
    try {
      url = new URL(server.trim());
    } catch {
      return "";
    }
    if (url.protocol !== "http:") return "";
    const host = url.hostname.replace(/^\[|\]$/g, "");
    if (host === "localhost" || host === "127.0.0.1" || host === "::1") return "";
    return "This is a plain http:// URL for a remote host: the API key and captured pages would travel unencrypted. Use https://.";
  });
  // The graph is the source of truth while it is being edited: SvelteFlow
  // updates the bound arrays in place, so the pipeline is a plain derivation.
  // Only loading, importing or resetting replaces the arrays from outside.
  const initialFlow = flowFromPipeline(defaultPipeline());
  // SvelteFlow replaces the arrays instead of mutating them, and the docs
  // recommend raw state for nodes and edges: deep proxies make large graphs
  // slower and are unnecessary here.
  let nodes = $state.raw<FlowNode[]>(initialFlow.nodes);
  let edges = $state.raw<Edge[]>(initialFlow.edges);
  let pipeline = $derived(normalisePipeline(pipelineFromFlow(nodes, edges)));
  let delaySeconds = $state(String(DEFAULT_SETTINGS.delaySeconds));
  let recaptureMinutes = $state(
    String(DEFAULT_SETTINGS.recaptureMinutes),
  );

  let registries = $state<Registry[]>([]);
  let registryFileInput = $state<HTMLInputElement>();
  let importFileInput = $state<HTMLInputElement>();

  function setStatus(text: string, kind = ""): void {
    statusText = text;
    statusKind = kind;
  }

  function handleError(error: unknown): void {
    setStatus(String((error as Error).message || error), "err");
  }

  function guard(task: () => Promise<void> | void): void {
    Promise.resolve()
      .then(task)
      .catch(handleError);
  }

  /// Parses and normalises the entered URL. mem2 serves its API at the root, so
  /// a path prefix is rejected rather than silently producing /base/capture.
  function parseServer(): string {
    const raw = server.trim().replace(/\/+$/, "");
    if (!raw) throw new Error("Enter the mem2 server URL.");
    let url: URL;
    try {
      url = new URL(raw);
    } catch (_) {
      throw new Error("That is not a valid URL.");
    }
    if (url.protocol !== "http:" && url.protocol !== "https:") {
      throw new Error("The server URL must start with http:// or https://.");
    }
    if (url.username || url.password || url.search || url.hash) {
      throw new Error(
        "Use the base URL only; no credentials, query or fragment.",
      );
    }
    if (url.pathname !== "/" && url.pathname !== "") {
      throw new Error("Use the origin only: mem2 serves its API at the root.");
    }
    return url.origin;
  }

  function numberField(
    label: string,
    value: string,
    min: number,
    max: number,
    fallback: number,
  ): number {
    const raw = value.trim();
    if (!raw) return fallback;
    const number = Number(raw);
    if (!Number.isFinite(number)) {
      throw new Error(`${label} must be a number.`);
    }
    return Math.min(max, Math.max(min, Math.round(number)));
  }

  function collect(): Settings {
    const graph = pipeline;
    const errors = validatePipeline(graph);
    if (errors.length) {
      throw new Error(`The pipeline is not valid: ${errors[0]}`);
    }
    return {
      serverUrl: parseServer(),
      apiKey: apiKey.trim(),
      autoCapture: auto,
      delaySeconds: numberField(
        "Wait before reading",
        delaySeconds,
        0,
        15,
        DEFAULT_SETTINGS.delaySeconds,
      ),
      recaptureMinutes: numberField(
        "Recapture after",
        recaptureMinutes,
        0,
        10_080,
        DEFAULT_SETTINGS.recaptureMinutes,
      ),
      pipeline: graph,
    };
  }

  function fill(settings: Settings): void {
    server = settings.serverUrl || DEFAULT_SETTINGS.serverUrl;
    apiKey = settings.apiKey || "";
    auto = settings.autoCapture;
    const flow = flowFromPipeline(settings.pipeline);
    nodes = flow.nodes;
    edges = flow.edges;
    delaySeconds = String(settings.delaySeconds);
    recaptureMinutes = String(settings.recaptureMinutes);
  }

  async function hostAccess(): Promise<boolean> {
    try {
      return await chrome.permissions.contains({
        origins: ["http://*/*", "https://*/*"],
      });
    } catch (_) {
      return false;
    }
  }

  async function save(): Promise<void> {
    let settings: Settings;
    try {
      settings = collect();
    } catch (error) {
      handleError(error);
      return;
    }

    const previous = await getSettings();
    await saveSettings(settings);
    // Reflect clamped values back into the form. `getSettings` also clears an
    // old "revoked" block when the key changed.
    fill(await getSettings());

    if (settings.apiKey !== previous.apiKey) {
      // Re-arm the outbox after a key change so queued captures resume.
      chrome.runtime.sendMessage({ type: "queue-wake" }, () => {
        void chrome.runtime.lastError;
      });
    }

    const notes: string[] = [];
    if (!settings.apiKey) {
      notes.push("Automatic capture stays idle until an API key is set.");
    }
    if (
      settings.autoCapture &&
      settings.pipeline.nodes.some(
        (node) =>
          node.kind === "url" &&
          node.action === "allow" &&
          !(node.patterns || []).length,
      )
    ) {
      notes.push(
        "A URL allow node has no patterns, so pages that reach it are skipped.",
      );
    }
    if (!(await hostAccess())) {
      notes.push(
        "Host access was not granted; enable site access for the extension.",
      );
    }

    setStatus(
      notes.length ? `Saved. ${notes.join(" ")}` : "Saved.",
      notes.length ? "err" : "ok",
    );
  }

  async function test(): Promise<void> {
    let serverUrl: string;
    try {
      serverUrl = parseServer();
    } catch (error) {
      handleError(error);
      return;
    }

    const key = apiKey.trim();
    setStatus("Checking…");
    try {
      const response = await fetch(`${serverUrl}/health`);
      if (!response.ok) {
        throw new Error(`the server answered HTTP ${response.status}`);
      }
      const health: any = await response.json();
      const documents =
        health.counts && typeof health.counts.documents === "number"
          ? health.counts.documents
          : 0;

      let credential = "no API key set";
      if (key) {
        const meResponse = await fetch(`${serverUrl}/api/me`, {
          headers: { authorization: `Bearer ${key}` },
        });
        if (meResponse.status === 401 || meResponse.status === 403) {
          throw new Error(
            "the API key was rejected — create a new one in mem2 → Settings",
          );
        }
        if (!meResponse.ok) {
          throw new Error(`the key check answered HTTP ${meResponse.status}`);
        }
        const me: any = await meResponse.json();
        const user = (me && me.user) || {};
        credential = `key for ${
          user.display_name || user.subject || "this user"
        }`;
      }

      setStatus(
        `Connected · schema v${health.schema_version} · ${documents} document${
          documents === 1 ? "" : "s"
        } · ${health.embedding_model} (${health.embedding_dim} dims) · ${
          health.auth_mode || "auth"
        } · ${credential}`,
        "ok",
      );
    } catch (error) {
      handleError(
        new Error(
          `Connection check failed: ${(error as Error).message || error}`,
        ),
      );
    }
  }

  function resetFilters(): void {
    auto = DEFAULT_SETTINGS.autoCapture;
    const flow = flowFromPipeline(defaultPipeline());
    nodes = flow.nodes;
    edges = flow.edges;
    delaySeconds = String(DEFAULT_SETTINGS.delaySeconds);
    recaptureMinutes = String(DEFAULT_SETTINGS.recaptureMinutes);
    setStatus("Default pipeline restored; press Save to apply it.");
  }

  async function renderRegistries(): Promise<void> {
    registries = await readRegistries();
  }

  async function removeRegistry(id: string): Promise<void> {
    const next = (await readRegistries()).filter(
      (registry) => registry.id !== id,
    );
    await saveRegistries(next);
    await renderRegistries();
    setStatus("Registry removed.", "ok");
  }

  async function uploadRegistry(file: File): Promise<void> {
    if (file.size > MAX_REGISTRY_BYTES) {
      throw new Error(
        `That file is larger than ${Math.round(MAX_REGISTRY_BYTES / 1024)} KiB.`,
      );
    }
    let data: unknown;
    try {
      data = JSON.parse(await file.text());
    } catch (_) {
      throw new Error("That file is not valid JSON.");
    }
    const registry = registryFromFile(data, file.name);
    const existing = await readRegistries();
    // The name is the identity: uploading a corrected list with the same name
    // replaces the old one instead of stacking two sets of rules that may
    // disagree.
    const key = (entry: Registry): string => entry.name.trim().toLowerCase();
    const replaced = existing.find((entry) => key(entry) === key(registry));
    const next = replaced
      ? existing.map((entry) =>
          key(entry) === key(registry) ? { ...registry, id: entry.id } : entry,
        )
      : [registry, ...existing];
    await saveRegistries(next);
    await renderRegistries();
    setStatus(
      `${
        replaced ? "Replaced" : "Added"
      } “${registry.name}” · ${registry.patterns.length} pattern${
        registry.patterns.length === 1 ? "" : "s"
      }.`,
      "ok",
    );
  }

  async function exportSettings(): Promise<void> {
    const [settings, savedRegistries] = await Promise.all([
      getSettings(),
      readRegistries(),
    ]);
    const data = {
      version: 3,
      exportedAt: new Date().toISOString(),
      settings: { ...settings, apiKey: "" },
      registries: savedRegistries,
    };
    const blob = new Blob([JSON.stringify(data, null, 2)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `mem2-collector-${new Date().toISOString().slice(0, 10)}.json`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1_000);
    setStatus("Exported settings without the API key.", "ok");
  }

  async function importSettings(file: File): Promise<void> {
    let data: any;
    try {
      data = JSON.parse(await file.text());
    } catch (_) {
      throw new Error("That file is not valid JSON.");
    }
    const incoming = data && data.settings ? data.settings : data;
    if (
      !incoming ||
      typeof incoming !== "object" ||
      Array.isArray(incoming)
    ) {
      throw new Error("That file does not contain settings.");
    }
    if (incoming.pipeline === undefined) {
      throw new Error("The imported settings have no pipeline.");
    }
    try {
      incoming.pipeline = normalisePipeline(parsePipeline(incoming.pipeline));
    } catch (error) {
      throw new Error(
        `The imported pipeline is not valid: ${
          (error as Error).message || error
        }`,
      );
    }
    let importedRegistries: Registry[] | null = null;
    if (data && data.registries !== undefined) {
      if (!Array.isArray(data.registries)) {
        throw new Error("The registries field must be an array.");
      }
      importedRegistries = data.registries.map((entry: any) => {
        const parsed = parseStoredRegistry(entry);
        return {
          ...parsed,
          id: String(entry.id || crypto.randomUUID()),
          addedAt: Number(entry.addedAt) || Date.now(),
        };
      });
    }

    const current = await getSettings();
    // An API key is profile-specific; never replace the working one with the
    // blank placeholder an export contains.
    const merged: Settings = {
      serverUrl: incoming.serverUrl ?? current.serverUrl,
      apiKey: current.apiKey,
      autoCapture: incoming.autoCapture ?? current.autoCapture,
      delaySeconds: incoming.delaySeconds ?? current.delaySeconds,
      recaptureMinutes: incoming.recaptureMinutes ?? current.recaptureMinutes,
      pipeline: incoming.pipeline,
    };
    await saveSettings(merged);
    if (importedRegistries) {
      await saveRegistries(importedRegistries);
      await renderRegistries();
    }
    fill(await getSettings());
    setStatus(
      importedRegistries
        ? `Imported settings and ${importedRegistries.length} site registr${
            importedRegistries.length === 1 ? "y" : "ies"
          }. Your API key was kept.`
        : "Imported settings. Your API key was kept.",
      "ok",
    );
  }

  async function init(): Promise<void> {
    version = chrome.runtime.getManifest().version;
    fill(await getSettings());
    await renderRegistries();
  }

  function pickFile(input: HTMLInputElement | undefined): void {
    input?.click();
  }

  function onRegistryFile(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files && input.files[0];
    input.value = "";
    if (file) guard(() => uploadRegistry(file));
  }

  function onImportFile(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files && input.files[0];
    input.value = "";
    if (file) guard(() => importSettings(file));
  }

  function openSettings(): void {
    try {
      const serverUrl = parseServer();
      chrome.tabs.create({ url: `${serverUrl}/account` }, () => {
        void chrome.runtime.lastError;
      });
    } catch (error) {
      handleError(error);
    }
  }

  onMount(() => {
    guard(init);
  });
</script>

<header>
  <strong>◈ mem2 collector</strong>
  <span class="meta">v{version}</span>
</header>

<main>
  <h1>Your reading, captured automatically</h1>
  <p class="meta">
    Pages are read in this browser. mem2 receives the extracted text, title and
    URL and never fetches the page itself.
  </p>

  <section>
    <h2>Connection</h2>

    <label>
      Server URL
      <input
        type="url"
        spellcheck="false"
        placeholder="http://127.0.0.1:8799"
        bind:value={server}
      />
      {#if insecureHint}
        <span class="hint warn">{insecureHint}</span>
      {/if}
    </label>

    <label>
      API key
      <input
        type="password"
        spellcheck="false"
        autocomplete="off"
        placeholder="mem2_…"
        bind:value={apiKey}
      />
      <span class="hint">
        Create one in mem2 under <strong>Settings → API keys</strong>. The key can
        capture and search; it cannot manage other keys.
      </span>
    </label>

    <div class="actions">
      <button onclick={() => guard(save)}>Save</button>
      <button class="secondary" onclick={() => guard(test)}>
        Test connection
      </button>
      <button class="secondary" type="button" onclick={openSettings}>
        Open Settings
      </button>
    </div>
  </section>

  <section>
    <h2>Automatic capture</h2>

    <label class="check">
      <input type="checkbox" bind:checked={auto} />
      <span>
        Capture pages automatically when they finish loading
        <span class="meta">— manual captures always work.</span>
      </span>
    </label>

    <div class="grid">
      <label>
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

      <label>
        Recapture after
        <input
          type="number"
          min="0"
          step="10"
          value={recaptureMinutes}
          oninput={(event) => (recaptureMinutes = event.currentTarget.value)}
        />
        <span class="hint">
          Minutes. 0 means once per browser session; reloads within the window
          are skipped. mem2 also dedupes unchanged text.
        </span>
      </label>
    </div>

    <h3>Capture pipeline</h3>
    <p class="meta">
      The graph decides whether an automatically loaded page is captured. It
      starts at <strong>Page loaded</strong>, follows one output per node, and
      ends at <strong>Capture</strong> or <strong>Skip</strong>. Add filters and
      branches anywhere; every path needs an output for each result it can
      produce. Manual captures bypass the graph. Local/private addresses and the
      mem2 server itself are always skipped automatically.
    </p>

    <PipelineEditor bind:nodes bind:edges />

    <div class="actions">
      <button onclick={() => guard(save)}>Save pipeline</button>
      <button class="secondary" onclick={resetFilters}>Reset pipeline</button>
    </div>
  </section>

  <section>
    <h2>Site registries</h2>
    <p class="meta">
      Optional lists of sites to skip automatically, for example regional
      webmail, portals and search pages. Upload one file per list, named for what
      it covers (for example English sites and Russian sites). The extension
      ships no lists and uses only what you upload.
    </p>
    <div class="actions">
      <button
        class="secondary"
        type="button"
        onclick={() => pickFile(registryFileInput)}
      >
        Upload registry
      </button>
      <input
        type="file"
        accept="application/json,.json"
        hidden
        bind:this={registryFileInput}
        onchange={onRegistryFile}
      />
    </div>
    <ul class="registry-list">
      {#each registries as registry (registry.id)}
        <li>
          <span>
            {registry.name} · {registry.patterns.length} pattern{registry.patterns
              .length === 1
              ? ""
              : "s"}
          </span>
          <button
            type="button"
            class="secondary"
            onclick={() => guard(() => removeRegistry(registry.id))}
          >
            Remove
          </button>
        </li>
      {/each}
    </ul>
    {#if registries.length === 0}
      <p class="hint">No registries loaded.</p>
    {/if}
    <details class="registry-format">
      <summary>Registry format</summary>
      <pre>&#123;
  "Webmail": [
    &#123; "hostname": "mail.example.com" &#125;,
    &#123; "hostname": "*.mail.example.com" &#125;
  ],
  "Search": [
    &#123; "hostname": "*.example.org", "pathname": "/search*" &#125;,
    "https://example.net/docs/*"
  ]
&#125;</pre>
      <p class="hint">
        Top-level keys are categories, only for grouping in the file. The file
        name becomes the registry name. Each entry is a URLPattern input object
        or a full URLPattern string. The apex and its subdomains are separate
        patterns. Uploading the same file name again replaces that registry. A
        registry only removes pages from automatic capture; manual capture
        always works.
      </p>
    </details>
  </section>

  <section>
    <h2>Backup</h2>
    <p class="meta">
      Move your capture pipeline, connection settings and site registries to
      another browser profile. The API key is never included in an export.
    </p>
    <div class="actions">
      <button
        class="secondary"
        type="button"
        onclick={() => guard(exportSettings)}
      >
        Export settings
      </button>
      <button
        class="secondary"
        type="button"
        onclick={() => pickFile(importFileInput)}
      >
        Import settings
      </button>
      <input
        type="file"
        accept="application/json,.json"
        hidden
        bind:this={importFileInput}
        onchange={onImportFile}
      />
    </div>
  </section>

  <p class="status {statusKind}">{statusText}</p>

  <section class="note">
    <h2>Permissions and privacy</h2>
    <p>
      Automatic capture needs access to every http(s) page, so that permission is
      granted when you install the extension. Filtering happens in the browser:
      the page is read only when the graph reaches a node that needs it, and only
      pages that reach a Capture node are sent to your server.
    </p>
    <p>
      The API key is kept in this browser profile with
      <code>chrome.storage.local</code>; it is not synced and is only sent to the
      server above. A revoked key stops automatic capture and pauses the outbox
      until you save a new one. The current tab is skipped when it is mem2
      itself.
    </p>
    <p>
      <strong>Save page</strong> sends the readable text and the page URL, so
      re-capturing a page refreshes the same document.
      <strong>Save selection</strong> sends the selected text as a note without a
      URL, so it cannot overwrite the full page.
    </p>
    <p>
      The toolbar popup, the right-click menu, and
      <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
      (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) capture the current
      page immediately.
    </p>
  </section>
</main>
