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
  import { icons, type UiIcon } from "./icons";
  import type { Edge } from "@xyflow/svelte";
  import type { Registry, Settings } from "./types";

  type TabId = "connection" | "capture" | "backup" | "about";

  // `#pipeline` links written before the pipeline moved into the Capture tab
  // still land on the graph.
  const TAB_ALIASES: Record<string, TabId> = { pipeline: "capture" };

  const TABS: { id: TabId; label: string; icon: UiIcon }[] = [
    { id: "connection", label: "Connection", icon: icons.connection },
    { id: "capture", label: "Capture", icon: icons.capture },
    { id: "backup", label: "Backup", icon: icons.backup },
    { id: "about", label: "About", icon: icons.about },
  ];

  const BrandIcon = icons.capture;
  const ConnectionIcon = icons.connection;
  const CaptureIcon = icons.capture;
  const PipelineIcon = icons.pipeline;
  const BackupIcon = icons.backup;
  const AboutIcon = icons.about;
  const SaveIcon = icons.save;
  const CheckIcon = icons.check;
  const FailedIcon = icons.failed;
  const LoaderIcon = icons.loading;
  const CloseIcon = icons.close;
  const ExternalIcon = icons.external;
  const ResetIcon = icons.reset;
  const ExportIcon = icons.download;
  const ImportIcon = icons.upload;
  const KeyIcon = icons.key;
  const ServerIcon = icons.server;
  const PrivacyIcon = icons.privacy;

  function tabFromHash(): TabId {
    const hash =
      typeof location === "undefined" ? "" : location.hash.replace(/^#/, "");
    const id = TAB_ALIASES[hash] ?? (hash as TabId);
    return TABS.some((entry) => entry.id === id) ? id : "connection";
  }

  let tab = $state<TabId>(tabFromHash());
  let version = $state("");
  let statusText = $state("");
  let statusKind = $state("");
  let statusTimer: ReturnType<typeof setTimeout> | null = null;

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
  let importFileInput = $state<HTMLInputElement>();

  let testing = $state(false);
  let testResult = $state<{ ok: boolean; title: string; detail: string } | null>(
    null,
  );

  function setStatus(text: string, kind = ""): void {
    statusText = text;
    statusKind = kind;
    if (statusTimer) clearTimeout(statusTimer);
    statusTimer = null;
    if (!text) return;
    statusTimer = setTimeout(
      () => {
        statusText = "";
        statusKind = "";
        statusTimer = null;
      },
      kind === "err" ? 9000 : 5000,
    );
  }

  function selectTab(next: TabId): void {
    tab = next;
    if (typeof history !== "undefined") {
      history.replaceState(null, "", `#${next}`);
    }
  }

  function onTabKey(event: KeyboardEvent, index: number): void {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    const direction = event.key === "ArrowRight" ? 1 : -1;
    const next = TABS[(index + direction + TABS.length) % TABS.length];
    selectTab(next.id);
    document.getElementById(`tab-${next.id}`)?.focus();
  }

  function markConnectionDirty(): void {
    if (testResult) testResult = null;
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

    if (testing) return;
    const key = apiKey.trim();
    testing = true;
    testResult = null;
    setStatus("Checking the connection…");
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

      testResult = {
        ok: true,
        title: "Connected",
        detail: `Schema v${health.schema_version} · ${documents} document${
          documents === 1 ? "" : "s"
        } · ${health.embedding_model} (${health.embedding_dim} dims) · ${
          health.auth_mode || "auth"
        } · ${credential}`,
      };
      setStatus("Connection OK.", "ok");
    } catch (error) {
      testResult = {
        ok: false,
        title: "Connection failed",
        detail: String((error as Error).message || error),
      };
      setStatus(
        `Connection check failed: ${(error as Error).message || error}`,
        "err",
      );
    } finally {
      testing = false;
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
    setStatus("Site list removed.", "ok");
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

  function uploadFromEditor(file: File): void {
    guard(() => uploadRegistry(file));
  }

  function removeFromEditor(id: string): void {
    guard(() => removeRegistry(id));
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
    link.download = `mem2-capture-${new Date().toISOString().slice(0, 10)}.json`;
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
        ? `Imported settings and ${importedRegistries.length} site list${
            importedRegistries.length === 1 ? "" : "s"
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

  function openServer(): void {
    try {
      const serverUrl = parseServer();
      chrome.tabs.create({ url: serverUrl }, () => {
        void chrome.runtime.lastError;
      });
    } catch (error) {
      handleError(error);
    }
  }

  onMount(() => {
    guard(init);
    const syncHash = () => {
      tab = tabFromHash();
    };
    window.addEventListener("hashchange", syncHash);
    return () => {
      window.removeEventListener("hashchange", syncHash);
      if (statusTimer) clearTimeout(statusTimer);
    };
  });
</script>

<header class="app-header">
  <div class="app-header-inner">
    <div class="brand">
      <span class="brand-mark" aria-hidden="true">
        <BrandIcon class="brand-icon" />
      </span>
      <div class="brand-copy">
        <strong>mem2 Capture</strong>
        <span class="meta">Settings · v{version}</span>
      </div>
    </div>
    <button class="secondary with-icon" type="button" onclick={openServer}>
      <ExternalIcon class="icon-sm" aria-hidden="true" /> Open mem2
    </button>
  </div>
</header>

<div class="options-shell">
  <div class="tabs" role="tablist" aria-label="Settings sections">
    {#each TABS as entry, index (entry.id)}
      {@const TabIcon = entry.icon}
      <button
        id={`tab-${entry.id}`}
        class:active={tab === entry.id}
        type="button"
        role="tab"
        aria-selected={tab === entry.id}
        aria-controls={`panel-${entry.id}`}
        tabindex={tab === entry.id ? 0 : -1}
        onclick={() => selectTab(entry.id)}
        onkeydown={(event) => onTabKey(event, index)}
      >
        <TabIcon class="icon-sm" aria-hidden="true" />
        <span>{entry.label}</span>
      </button>
    {/each}
  </div>

  <main class="panels">
      <div
        id="panel-connection"
        role="tabpanel"
        aria-labelledby="tab-connection"
        class="panel"
        hidden={tab !== "connection"}
      >
        <div class="panel-head">
          <h1><ConnectionIcon class="heading-icon" /> Connection</h1>
          <p class="meta">
            Point the extension at your mem2 server. Pages are read in this
            browser; mem2 receives the extracted text, title and URL and never
            fetches the page itself.
          </p>
        </div>

        <div class="panel-body form-grid">
          <label class="field span-all">
            <span class="field-label">
              <ServerIcon class="icon-sm" aria-hidden="true" /> Server URL
            </span>
            <input
              type="url"
              spellcheck="false"
              placeholder="http://127.0.0.1:8799"
              bind:value={server}
              oninput={markConnectionDirty}
            />
            {#if insecureHint}
              <span class="hint warn">{insecureHint}</span>
            {/if}
          </label>

          <label class="field span-all">
            <span class="field-label">
              <KeyIcon class="icon-sm" aria-hidden="true" /> API key
            </span>
            <input
              type="password"
              spellcheck="false"
              autocomplete="off"
              placeholder="mem2_…"
              bind:value={apiKey}
              oninput={markConnectionDirty}
            />
            <span class="hint">
              Create one in mem2 under <strong>Settings → API keys</strong>. The
              key can capture and search; it cannot manage other keys.
            </span>
          </label>

          <div class="actions span-all">
            <button class="with-icon" onclick={() => guard(save)}>
              <SaveIcon class="icon-sm" aria-hidden="true" /> Save connection
            </button>
            <button
              class="secondary with-icon"
              disabled={testing}
              onclick={() => guard(test)}
            >
              {#if testing}
                <LoaderIcon class="icon-sm spin" aria-hidden="true" /> Testing…
              {:else}
                <ConnectionIcon class="icon-sm" aria-hidden="true" /> Test connection
              {/if}
            </button>
            <button
              class="secondary with-icon"
              type="button"
              onclick={openSettings}
            >
              <KeyIcon class="icon-sm" aria-hidden="true" /> Create API key
            </button>
          </div>

          {#if testResult}
            {@const ResultIcon = testResult.ok ? CheckIcon : FailedIcon}
            <div
              class="test-result {testResult.ok ? 'ok' : 'err'} span-all"
              role="status"
            >
              <span class="test-icon" aria-hidden="true">
                <ResultIcon class="icon-md" />
              </span>
              <div class="test-copy">
                <strong>{testResult.title}</strong>
                <span>{testResult.detail}</span>
              </div>
            </div>
          {/if}
        </div>
      </div>
      <div
        id="panel-capture"
        role="tabpanel"
        aria-labelledby="tab-capture"
        class="panel"
        hidden={tab !== "capture"}
      >
        <div class="panel-head head-split">
          <div>
            <h1><CaptureIcon class="heading-icon" /> Automatic capture</h1>
            <p class="meta">
              Choose when pages are read, then shape the rules that decide which
              pages are kept. Manual captures always work.
            </p>
          </div>
          <div class="actions panel-actions">
            <button class="with-icon" onclick={() => guard(save)}>
              <SaveIcon class="icon-sm" aria-hidden="true" /> Save
            </button>
          </div>
        </div>

        <div class="panel-body">
          <label class="check switch-row">
            <input type="checkbox" bind:checked={auto} />
            <span>
              <strong>Capture pages automatically when they finish loading</strong>
              <span class="meta">Manual captures always work.</span>
            </span>
          </label>

          <div class="grid-2">
            <label class="field">
              Wait before reading
              <input
                type="number"
                min="0"
                max="15"
                step="1"
                value={delaySeconds}
                oninput={(event) =>
                  (delaySeconds = event.currentTarget.value)}
              />
              <span class="hint">Seconds, for client-rendered pages.</span>
            </label>

            <label class="field">
              Recapture after
              <input
                type="number"
                min="0"
                step="10"
                value={recaptureMinutes}
                oninput={(event) =>
                  (recaptureMinutes = event.currentTarget.value)}
              />
              <span class="hint">
                Minutes. 0 means once per browser session; reloads within the
                window are skipped. mem2 also dedupes unchanged text.
              </span>
            </label>
          </div>
        </div>

        <div class="pipeline-section">
          <div class="section-head">
            <div>
              <h2><PipelineIcon class="heading-icon" /> Capture pipeline</h2>
              <p class="meta">
                A graph decides whether an automatically loaded page is captured.
                It starts at <strong>Page loaded</strong>, follows one output per
                node, and ends at <strong>Capture</strong> or
                <strong>Skip</strong>. Use a <strong>Site switch</strong> to give
                YouTube or any other site its own branch. Manual captures bypass
                the graph. Local and private addresses and the mem2 server itself
                are always skipped.
              </p>
            </div>
            <div class="actions section-actions">
              <button class="secondary with-icon" onclick={resetFilters}>
                <ResetIcon class="icon-sm" aria-hidden="true" /> Reset pipeline
              </button>
            </div>
          </div>

          <PipelineEditor
            bind:nodes
            bind:edges
            active={tab === "capture"}
            registries={registries}
            onuploadregistry={uploadFromEditor}
            onremoveregistry={removeFromEditor}
          />
        </div>
      </div>
      <div
        id="panel-backup"
        role="tabpanel"
        aria-labelledby="tab-backup"
        class="panel"
        hidden={tab !== "backup"}
      >
        <div class="panel-head">
          <h1><BackupIcon class="heading-icon" /> Backup</h1>
          <p class="meta">
            Move your pipeline, connection settings and uploaded site lists to
            another browser profile. The API key is never included in an export.
          </p>
        </div>

        <div class="panel-body">
          <div class="action-card">
            <div class="action-copy">
              <strong>Export settings</strong>
              <span class="meta">
                Downloads a JSON file with the pipeline, site lists and
                connection settings — without the API key.
              </span>
            </div>
            <button
              class="secondary with-icon"
              type="button"
              onclick={() => guard(exportSettings)}
            >
              <ExportIcon class="icon-sm" aria-hidden="true" /> Export
            </button>
          </div>

          <div class="action-card">
            <div class="action-copy">
              <strong>Import settings</strong>
              <span class="meta">
                Replaces the pipeline and, when present, the site lists. The API
                key already configured in this profile is kept.
              </span>
            </div>
            <button
              class="secondary with-icon"
              type="button"
              onclick={() => pickFile(importFileInput)}
            >
              <ImportIcon class="icon-sm" aria-hidden="true" /> Import
            </button>
            <input
              type="file"
              accept="application/json,.json"
              hidden
              bind:this={importFileInput}
              onchange={onImportFile}
            />
          </div>
        </div>
      </div>
      <div
        id="panel-about"
        role="tabpanel"
        aria-labelledby="tab-about"
        class="panel"
        hidden={tab !== "about"}
      >
        <div class="panel-head">
          <h1><AboutIcon class="heading-icon" /> About mem2 Capture</h1>
          <p class="meta">
            Version {version}. Automatic capture needs access to every http(s)
            page so it can decide whether a page is worth reading.
          </p>
        </div>

        <div class="panel-body prose">
          <h2>Permissions and privacy</h2>
          <p>
            Filtering happens in the browser: the page is read only when the
            graph reaches a node that needs it, and only pages that reach a
            <strong>Capture</strong> node are sent to your server. The API key is
            kept in this browser profile with <code>chrome.storage.local</code>;
            it is not synced and is only sent to the server above. A revoked key
            stops automatic capture and pauses the outbox until you save a new
            one. The current tab is skipped when it is mem2 itself.
          </p>

          <h2>Capture modes</h2>
          <p>
            <strong>Save page</strong> sends the readable text and the page URL,
            so re-capturing a page refreshes the same document.
            <strong>Save selection</strong> sends the selected text as a note
            without a URL, so it cannot overwrite the full page.
          </p>

          <h2>Shortcuts</h2>
          <p>
            The toolbar popup, the right-click menu, and
            <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>
            (<kbd>⌘</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> on macOS) capture the
            current page immediately.
          </p>

          <h2>Site lists</h2>
          <p>
            Site lists are optional JSON files of URLPatterns. Add a
            <strong>Site list</strong> node to the pipeline to use them; upload
            and remove lists in that node's settings panel. A list only removes
            pages from automatic capture, manual capture always works.
          </p>

          <div class="privacy-badge">
            <PrivacyIcon class="icon-md" aria-hidden="true" />
            <span>
              Pages are read locally. Only the extracted text and URL are sent,
              and only when the pipeline reaches Capture.
            </span>
          </div>
        </div>
      </div>
  </main>
</div>

{#if statusText}
  <div class="toast {statusKind}" role="status" aria-live="polite">
    {#if statusKind === "ok"}
      <CheckIcon class="icon-sm toast-icon" aria-hidden="true" />
    {:else if statusKind === "err"}
      <FailedIcon class="icon-sm toast-icon" aria-hidden="true" />
    {/if}
    <span class="toast-text">{statusText}</span>
    <button
      type="button"
      class="toast-close"
      aria-label="Dismiss"
      onclick={() => setStatus("")}
    >
      <CloseIcon class="icon-sm" aria-hidden="true" />
    </button>
  </div>
{/if}

<style>
  .app-header {
    padding: 0;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }

  .app-header-inner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    width: 100%;
    max-width: 1180px;
    margin: 0 auto;
    padding: 14px 24px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
  }

  .brand-mark {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border: 1px solid color-mix(in srgb, var(--accent) 45%, var(--line));
    border-radius: 10px;
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    color: var(--accent);
  }

  .brand-icon {
    width: 20px;
    height: 20px;
  }

  .brand-copy {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .brand-copy strong {
    letter-spacing: 0.02em;
  }

  .options-shell {
    max-width: 1180px;
    margin: 0 auto;
    padding: 0 24px 56px;
  }

  .tabs {
    display: flex;
    gap: 2px;
    margin-bottom: 22px;
    border-bottom: 1px solid var(--line);
    overflow-x: auto;
  }

  .tabs button {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 12px 14px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--dim);
    font-size: 13px;
    font-weight: 600;
    white-space: nowrap;
  }

  .tabs button:hover {
    background: color-mix(in srgb, var(--accent) 9%, transparent);
    color: var(--fg);
    filter: none;
  }

  .tabs button.active {
    border-bottom-color: var(--accent);
    color: var(--fg);
  }

  .panels {
    display: block;
    padding: 0;
  }

  .panel {
    display: flex;
    flex-direction: column;
    gap: 18px;
  }

  .panel-head h1 {
    display: flex;
    align-items: center;
    gap: 9px;
    margin: 0 0 6px;
    font-size: 24px;
    line-height: 1.2;
  }

  /* Icons are passed as a class to the generated SVG components, so the rule
     must be global; a scoped selector would never match outside this template. */
  :global(.heading-icon) {
    flex: none;
    width: 22px;
    height: 22px;
    color: var(--accent);
  }

  .panel-head p {
    max-width: 880px;
    margin: 0;
    line-height: 1.5;
  }

  .head-split {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    flex-wrap: wrap;
  }

  .panel-actions {
    flex: none;
    margin-top: 2px;
  }

  .panel-body {
    display: flex;
    flex-direction: column;
    gap: 16px;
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

  .section-head p {
    max-width: 880px;
    margin: 0;
    line-height: 1.5;
  }

  .section-head :global(.heading-icon) {
    width: 18px;
    height: 18px;
  }

  .section-actions {
    flex: none;
    margin-top: 2px;
  }

  .form-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px 18px;
  }

  .span-all {
    grid-column: 1 / -1;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    color: var(--dim);
    font-size: 13px;
  }

  .field-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--fg);
    font-weight: 600;
  }

  .field input {
    margin: 0;
  }

  .grid-2 {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 0 18px;
  }

  .check.switch-row {
    margin: 0;
    padding: 14px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
  }

  .check.switch-row strong {
    font-weight: 600;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .with-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
  }

  .test-result {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 13px 15px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
  }

  .test-result.ok {
    border-color: #2e5c37;
    background: color-mix(in srgb, var(--ok) 6%, var(--panel));
  }

  .test-result.err {
    border-color: #5c2e2e;
    background: color-mix(in srgb, var(--err) 6%, var(--panel));
  }

  .test-icon {
    display: grid;
    place-items: center;
    flex: none;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: color-mix(in srgb, var(--dim) 12%, transparent);
    color: var(--dim);
  }

  .test-result.ok .test-icon {
    background: color-mix(in srgb, var(--ok) 16%, transparent);
    color: var(--ok);
  }

  .test-result.err .test-icon {
    background: color-mix(in srgb, var(--err) 16%, transparent);
    color: var(--err);
  }

  .test-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .test-copy strong {
    color: var(--fg);
  }

  .test-result.ok .test-copy strong {
    color: var(--ok);
  }

  .test-result.err .test-copy strong {
    color: var(--err);
  }

  .test-copy span {
    color: var(--dim);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .action-card {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 15px 16px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--panel);
  }

  .action-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }

  .action-copy strong {
    color: var(--fg);
  }

  .action-copy .meta {
    max-width: 680px;
  }

  .prose {
    display: block;
    max-width: 880px;
    color: var(--dim);
    line-height: 1.55;
  }

  .prose h2 {
    margin: 22px 0 6px;
    color: var(--fg);
    font-size: 15px;
  }

  .prose h2:first-child {
    margin-top: 0;
  }

  .prose p {
    margin: 8px 0;
  }

  .privacy-badge {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-top: 22px;
    padding: 13px 15px;
    border: 1px solid color-mix(in srgb, var(--ok) 36%, var(--line));
    border-radius: 10px;
    background: color-mix(in srgb, var(--ok) 6%, var(--panel));
    color: var(--fg);
  }

  .privacy-badge :global(svg) {
    flex: none;
    margin-top: 1px;
    color: var(--ok);
  }

  .toast {
    position: fixed;
    right: 22px;
    bottom: 22px;
    z-index: 100;
    display: flex;
    align-items: flex-start;
    gap: 9px;
    width: min(440px, calc(100vw - 32px));
    padding: 12px 13px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: #1b2129;
    box-shadow: 0 16px 44px rgb(0 0 0 / 45%);
    color: var(--fg);
    font-size: 12px;
    line-height: 1.45;
  }

  .toast.ok {
    border-color: #2e5c37;
  }

  .toast.err {
    border-color: #5c2e2e;
  }

  .toast-icon {
    flex: none;
    margin-top: 2px;
  }

  .toast.ok :global(.toast-icon) {
    color: var(--ok);
  }

  .toast.err :global(.toast-icon) {
    color: var(--err);
  }

  .toast-text {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .toast-close {
    flex: none;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--dim);
  }

  .toast-close:hover {
    background: color-mix(in srgb, var(--err) 14%, transparent);
    color: var(--err);
    filter: none;
  }

  /* Give the editor more room once the window is comfortably desktop-sized. */
  @media (min-width: 1440px) {
    .app-header-inner,
    .options-shell {
      max-width: 1400px;
    }
  }

  @media (min-width: 1800px) {
    .app-header-inner,
    .options-shell {
      max-width: 1600px;
    }
  }

  @media (max-width: 820px) {
    .app-header-inner,
    .options-shell {
      padding-left: 16px;
      padding-right: 16px;
    }

    .form-grid {
      grid-template-columns: 1fr;
    }

    .action-card {
      align-items: flex-start;
      flex-direction: column;
    }

    .panel-head h1 {
      font-size: 21px;
    }
  }

  @media (max-width: 560px) {
    .tabs button span {
      display: none;
    }

    .tabs button {
      padding: 12px 16px;
    }
  }
</style>
