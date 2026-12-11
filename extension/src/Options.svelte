<script lang="ts">
  import type { Edge } from "@xyflow/svelte";
  import { Button, LanguageToggle, ThemeToggle, Toast } from "mem2-ui";
  import { onMount } from "svelte";

  import { icons, type UiIcon } from "./icons";
  import { mem2Health, mem2Me } from "./mem2-client";
  import AboutPanel from "./options/AboutPanel.svelte";
  import BackupPanel from "./options/BackupPanel.svelte";
  import CapturePanel from "./options/CapturePanel.svelte";
  import ConnectionPanel from "./options/ConnectionPanel.svelte";
  import { m } from "./paraglide/messages.js";
  import {
    canonicalPipeline,
    flowFromPipeline,
    normalisePipeline,
    pipelineFromFlow,
    type FlowNode,
  } from "./pipeline-ui";
  import { MAX_REGISTRY_BYTES, readRegistries, registryFromFile, saveRegistries } from "./policy";
  import {
    DEFAULT_SETTINGS,
    defaultPipeline,
    getSettings,
    parsePipeline,
    saveSettings,
    validatePipeline,
  } from "./settings";
  import {
    pushSettingsBackup,
    pullSettingsBackup,
    autoPushSettings,
    markSynced,
    pullSettingsBackupIfPresent,
    readSyncedAt,
    registriesFromBackup,
    settingsBackup,
    settingsBackupFrom,
  } from "./sync";
  import type { Pipeline, Registry, Settings } from "./types";

  type TabId = "connection" | "capture" | "backup" | "about";

  // `#pipeline` links written before the pipeline moved into the Capture tab
  // still land on the graph.
  const TAB_ALIASES: Record<string, TabId> = { pipeline: "capture" };

  // Labels are computed inside the component, not at module level: module code
  // runs before the locale is installed, so m.*() there would freeze the
  // language the bundle was imported with.
  const TAB_IDS: TabId[] = ["connection", "capture", "backup", "about"];
  const tabs = $derived<{ id: TabId; label: string; icon: UiIcon }[]>([
    { id: "connection", label: m.connection_title(), icon: icons.connection },
    { id: "capture", label: m.options_tab_capture(), icon: icons.capture },
    { id: "backup", label: m.backup_title(), icon: icons.backup },
    { id: "about", label: m.options_tab_about(), icon: icons.about },
  ]);

  const ExternalIcon = icons.external;

  function tabFromHash(): TabId {
    const hash = typeof location === "undefined" ? "" : location.hash.replace(/^#/, "");
    const id = TAB_ALIASES[hash] ?? (hash as TabId);
    return TAB_IDS.includes(id) ? id : "connection";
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
    return m.options_insecure_hint();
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
  let recaptureMinutes = $state(String(DEFAULT_SETTINGS.recaptureMinutes));
  let autoSync = $state(DEFAULT_SETTINGS.autoSync);

  // Unsaved-changes tracking for the capture settings, mirroring the web
  // retention editor. The snapshot covers the pipeline plus the auto/delay
  // fields; fill() records it on load, after save, and after backup import.
  let savedCapture = $state<string | null>(null);
  function captureSnapshot(
    p: Pipeline,
    autoCapture: boolean,
    delay: number,
    recapture: number,
  ): string {
    return JSON.stringify({
      pipeline: canonicalPipeline(p),
      autoCapture,
      delaySeconds: delay,
      recaptureMinutes: recapture,
    });
  }
  const captureDirty = $derived.by(() => {
    if (savedCapture === null) return false;
    try {
      return (
        captureSnapshot(
          pipeline,
          auto,
          numberField(
            m.captureopts_wait_before_reading(),
            delaySeconds,
            0,
            15,
            DEFAULT_SETTINGS.delaySeconds,
          ),
          numberField(
            m.captureopts_new_encounter_after(),
            recaptureMinutes,
            0,
            10_080,
            DEFAULT_SETTINGS.recaptureMinutes,
          ),
        ) !== savedCapture
      );
    } catch {
      return true;
    }
  });
  $effect(() => {
    if (!captureDirty) return;
    const handler = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", handler);
    return () => window.removeEventListener("beforeunload", handler);
  });

  let registries = $state<Registry[]>([]);

  let syncing = $state(false);

  let testing = $state(false);
  let testResult = $state<{
    ok: boolean;
    title: string;
    detail: string;
  } | null>(null);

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
    const next = tabs[(index + direction + tabs.length) % tabs.length];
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
    Promise.resolve().then(task).catch(handleError);
  }

  /// Parses and normalises the entered URL. mem2 serves its API at the root, so
  /// a path prefix is rejected rather than silently producing /base/capture.
  function parseServer(): string {
    const raw = server.trim().replace(/\/+$/, "");
    if (!raw) throw new Error(m.options_enter_server_url());
    let url: URL;
    try {
      url = new URL(raw);
    } catch (error) {
      throw new Error(m.options_invalid_url(), { cause: error });
    }
    if (url.protocol !== "http:" && url.protocol !== "https:") {
      throw new Error(m.options_server_url_scheme());
    }
    if (url.username || url.password || url.search || url.hash) {
      throw new Error(m.options_server_url_base_only());
    }
    if (url.pathname !== "/" && url.pathname !== "") {
      throw new Error(m.options_server_url_origin_only());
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
      throw new Error(m.options_number_must_be_number({ label }));
    }
    return Math.min(max, Math.max(min, Math.round(number)));
  }

  function collect(): Settings {
    const graph = pipeline;
    const errors = validatePipeline(graph);
    if (errors.length) {
      throw new Error(m.options_pipeline_invalid({ error: errors[0] }));
    }
    return {
      serverUrl: parseServer(),
      apiKey: apiKey.trim(),
      autoCapture: auto,
      delaySeconds: numberField(
        m.captureopts_wait_before_reading(),
        delaySeconds,
        0,
        15,
        DEFAULT_SETTINGS.delaySeconds,
      ),
      recaptureMinutes: numberField(
        m.captureopts_new_encounter_after(),
        recaptureMinutes,
        0,
        10_080,
        DEFAULT_SETTINGS.recaptureMinutes,
      ),
      autoSync,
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
    autoSync = settings.autoSync;
    savedCapture = captureSnapshot(
      settings.pipeline,
      settings.autoCapture,
      settings.delaySeconds,
      settings.recaptureMinutes,
    );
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

  /// Reconcile this profile with the server. The newer revision wins: the
  /// server copy is applied when it is newer than what this profile last wrote
  /// or applied, and a profile with no server backup publishes its own.
  async function syncSettings(): Promise<string> {
    const settings = await getSettings();
    if (!settings.autoSync || !settings.apiKey) return "";
    const last = await readSyncedAt();
    const data = await pullSettingsBackupIfPresent();
    if (data === null) {
      await pushSettingsBackup();
      return m.options_uploaded_settings();
    }
    const backup = settingsBackupFrom(data);
    if (!last || backup.exportedAt > last) {
      await applyBackup(data);
      await markSynced(backup.exportedAt);
      return m.options_synced_from_server();
    }
    return "";
  }

  async function setAutoSync(value: boolean): Promise<void> {
    const previous = autoSync;
    autoSync = value;
    try {
      const settings = await getSettings();
      settings.autoSync = value;
      await saveSettings(settings);
      if (!value) {
        setStatus(m.options_automatic_sync_off(), "ok");
        return;
      }
      if (!settings.apiKey) {
        setStatus(m.options_automatic_sync_needs_api_key(), "err");
        return;
      }
      const note = await syncSettings();
      if (note) {
        setStatus(note, "ok");
      } else {
        // The server copy is not newer, so this profile wins.
        await pushSettingsBackup();
        setStatus(m.options_uploaded_settings(), "ok");
      }
    } catch (error) {
      autoSync = previous;
      throw error;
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

    let syncError = "";
    if (settings.autoSync) {
      try {
        await autoPushSettings();
      } catch (error) {
        syncError = m.options_settings_sync_failed({
          error: String((error as Error).message || error),
        });
      }
    }

    const notes: string[] = [];
    if (!settings.apiKey) {
      notes.push(m.options_automatic_capture_idle_no_key());
    }
    if (!(await hostAccess())) {
      notes.push(m.options_host_access_not_granted());
    }
    if (syncError) notes.push(syncError);

    setStatus(
      notes.length ? m.options_saved_with_notes({ notes: notes.join(" ") }) : m.options_saved(),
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
    setStatus(m.options_checking_connection());
    try {
      const healthResult = await mem2Health({ serverUrl, apiKey: key });
      if (!healthResult.response) {
        // No response at all: the fetch itself failed; surface its message.
        throw healthResult.error instanceof Error
          ? healthResult.error
          : new Error(String(healthResult.error || "network error"));
      }
      if (!healthResult.response.ok) {
        throw new Error(m.options_server_answered_http({ status: healthResult.response.status }));
      }
      const health = healthResult.data;
      if (!health) {
        throw new Error(m.options_server_answered_http({ status: healthResult.response.status }));
      }
      const documents =
        health.counts && typeof health.counts.documents === "number" ? health.counts.documents : 0;

      let credential = m.options_no_api_key_set();
      if (key) {
        const meResult = await mem2Me({ serverUrl, apiKey: key });
        if (!meResult.response) {
          throw meResult.error instanceof Error
            ? meResult.error
            : new Error(String(meResult.error || "network error"));
        }
        if (meResult.response.status === 401 || meResult.response.status === 403) {
          throw new Error(m.options_api_key_rejected());
        }
        if (!meResult.response.ok) {
          throw new Error(m.options_key_check_http({ status: meResult.response.status }));
        }
        const user = meResult.data?.user || { display_name: null, subject: "" };
        credential = m.options_key_for_user({
          user: user.display_name || user.subject || m.options_this_user(),
        });
      }

      testResult = {
        ok: true,
        title: m.options_connected(),
        detail: m.options_connection_ok_detail({
          schema: health.schema_version,
          documents,
          model: health.embedding_model,
          dim: health.embedding_dim,
          auth: health.auth_mode || m.options_auth_fallback(),
          credential,
        }),
      };
      setStatus(m.options_connection_ok(), "ok");
    } catch (error) {
      testResult = {
        ok: false,
        title: m.options_connection_failed(),
        detail: String((error as Error).message || error),
      };
      setStatus(
        m.options_connection_check_failed({
          error: String((error as Error).message || error),
        }),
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
    setStatus(m.options_default_pipeline_restored());
  }

  async function renderRegistries(): Promise<void> {
    registries = await readRegistries();
  }

  async function removeRegistry(id: string): Promise<void> {
    const next = (await readRegistries()).filter((registry) => registry.id !== id);
    await saveRegistries(next);
    await renderRegistries();
    await autoPushSettings();
    setStatus(m.options_site_list_removed(), "ok");
  }

  async function uploadRegistry(file: File): Promise<void> {
    if (file.size > MAX_REGISTRY_BYTES) {
      throw new Error(m.options_file_too_large({ size: Math.round(MAX_REGISTRY_BYTES / 1024) }));
    }
    let data: unknown;
    try {
      data = JSON.parse(await file.text());
    } catch (error) {
      throw new Error(m.options_file_not_valid_json(), { cause: error });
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
    await autoPushSettings();
    setStatus(
      replaced
        ? m.options_site_list_replaced({ name: registry.name, count: registry.patterns.length })
        : m.options_site_list_added({ name: registry.name, count: registry.patterns.length }),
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
    const [settings, savedRegistries] = await Promise.all([getSettings(), readRegistries()]);
    const blob = new Blob([JSON.stringify(settingsBackup(settings, savedRegistries), null, 2)], {
      type: "application/json",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `mem2-capture-${new Date().toISOString().slice(0, 10)}.json`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1_000);
    setStatus(m.options_exported_without_api_key(), "ok");
  }

  /// Validate a backup and merge it over the current settings. The API key is
  /// profile-specific, so it always survives; everything else follows the
  /// backup. Returns the number of site lists replaced, or null when the
  /// backup carried none.
  async function applyBackup(data: unknown): Promise<number | null> {
    const backup = settingsBackupFrom(data);
    let pipeline;
    try {
      pipeline = normalisePipeline(parsePipeline(backup.settings.pipeline));
    } catch (error) {
      throw new Error(
        m.options_backup_pipeline_invalid({
          error: String((error as Error).message || error),
        }),
        {
          cause: error,
        },
      );
    }
    const importedRegistries = backup.registries ? registriesFromBackup(backup.registries) : null;

    const current = await getSettings();
    const incoming = backup.settings;
    const merged: Settings = {
      serverUrl: incoming.serverUrl ?? current.serverUrl,
      apiKey: current.apiKey,
      autoCapture: incoming.autoCapture ?? current.autoCapture,
      delaySeconds: incoming.delaySeconds ?? current.delaySeconds,
      recaptureMinutes: incoming.recaptureMinutes ?? current.recaptureMinutes,
      autoSync: current.autoSync,
      pipeline,
    };
    await saveSettings(merged);
    if (importedRegistries !== null) {
      await saveRegistries(importedRegistries);
      await renderRegistries();
    }
    fill(await getSettings());
    return importedRegistries === null ? null : importedRegistries.length;
  }

  async function importSettings(file: File): Promise<void> {
    let data: any;
    try {
      data = JSON.parse(await file.text());
    } catch (error) {
      throw new Error(m.options_file_not_valid_json(), { cause: error });
    }
    const count = await applyBackup(data);
    setStatus(
      count === null
        ? m.options_imported_kept_key()
        : m.options_imported_with_site_lists({ count }),
      "ok",
    );
    await autoPushSettings();
  }

  async function pushBackup(): Promise<void> {
    if (syncing) return;
    syncing = true;
    try {
      await pushSettingsBackup();
      setStatus(m.options_backed_up_without_api_key(), "ok");
    } finally {
      syncing = false;
    }
  }

  async function pullBackup(): Promise<void> {
    if (syncing) return;
    syncing = true;
    try {
      const data = await pullSettingsBackup();
      const backup = settingsBackupFrom(data);
      const count = await applyBackup(data);
      await markSynced(backup.exportedAt);
      setStatus(
        count === null
          ? m.options_restored_from_server_kept_key()
          : m.options_restored_with_site_lists({ count }),
        "ok",
      );
    } finally {
      syncing = false;
    }
  }

  async function init(): Promise<void> {
    version = chrome.runtime.getManifest().version;
    fill(await getSettings());
    await renderRegistries();
    const note = await syncSettings();
    if (note) setStatus(note, "ok");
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
      <img class="brand-mark" src="icons/base-128.png" alt="" width="36" height="36" />
      <div class="brand-copy">
        <strong>mem2 Capture</strong>
        <span class="meta">{m.options_settings_version({ version })}</span>
      </div>
    </div>
    <div class="header-actions">
      <ThemeToggle />
      <LanguageToggle />
      <Button variant="secondary" size="lg" onclick={openServer}>
        <ExternalIcon class="icon-sm" aria-hidden="true" />
        {m.options_open_mem2()}
      </Button>
    </div>
  </div>
</header>

<div class="options-shell">
  <div class="tabs" role="tablist" aria-label={m.options_settings_sections_aria()}>
    {#each tabs as entry, index (entry.id)}
      {const TabIcon = $derived(entry.icon)}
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
      <ConnectionPanel
        bind:server
        bind:apiKey
        {insecureHint}
        {testing}
        {testResult}
        onsave={() => guard(save)}
        ontest={() => guard(test)}
        oncreatekey={openSettings}
        ondirty={markConnectionDirty}
      />
    </div>
    <div
      id="panel-capture"
      role="tabpanel"
      aria-labelledby="tab-capture"
      class="panel"
      hidden={tab !== "capture"}
    >
      <CapturePanel
        bind:auto
        bind:delaySeconds
        bind:recaptureMinutes
        bind:nodes
        bind:edges
        {registries}
        active={tab === "capture"}
        dirty={captureDirty}
        onsave={() => guard(save)}
        onreset={resetFilters}
        onuploadregistry={uploadFromEditor}
        onremoveregistry={removeFromEditor}
      />
    </div>
    <div
      id="panel-backup"
      role="tabpanel"
      aria-labelledby="tab-backup"
      class="panel"
      hidden={tab !== "backup"}
    >
      <BackupPanel
        {autoSync}
        onexport={() => guard(exportSettings)}
        onimport={(file) => guard(() => importSettings(file))}
        onsyncpush={() => guard(pushBackup)}
        onsyncpull={() => guard(pullBackup)}
        onautosync={(value) => guard(() => setAutoSync(value))}
        {syncing}
      />
    </div>
    <div
      id="panel-about"
      role="tabpanel"
      aria-labelledby="tab-about"
      class="panel"
      hidden={tab !== "about"}
    >
      <AboutPanel {version} />
    </div>
  </main>
</div>

{#if statusText}
  <Toast text={statusText} kind={statusKind} ondismiss={() => setStatus("")} />
{/if}

<style>
  .app-header {
    padding: 0;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
  }

  .app-header-inner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    width: 100%;
    max-width: 1180px;
    margin: 0 auto;
    padding: 14px 24px;
  }

  .header-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 11px;
    min-width: 0;
  }

  .brand-mark {
    flex: none;
    width: 36px;
    height: 36px;
    border-radius: 10px;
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
