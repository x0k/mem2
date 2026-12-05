<script lang="ts">
  import { onMount } from "svelte";
  import {
    DEFAULT_SETTINGS,
    compilePattern,
    getSettings,
    saveSettings,
  } from "./settings";
  import {
    MAX_REGISTRY_BYTES,
    parseStoredRegistry,
    readRegistries,
    registryFromFile,
    saveRegistries,
  } from "./policy";
  import type { AutoMode, Registry, Settings } from "./types";

  let version = $state("");
  let statusText = $state("");
  let statusKind = $state("");

  let server = $state(DEFAULT_SETTINGS.serverUrl);
  let apiKey = $state("");
  let auto = $state(DEFAULT_SETTINGS.autoCapture);
  let mode = $state<AutoMode>(DEFAULT_SETTINGS.mode);
  let allowlist = $state(DEFAULT_SETTINGS.allowlist.join("\n"));
  let blocklist = $state(DEFAULT_SETTINGS.blocklist.join("\n"));
  let minChars = $state(String(DEFAULT_SETTINGS.minChars));
  let decisions = $state(DEFAULT_SETTINGS.decisions);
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

  /// One URLPattern per line; blank lines and # comments are ignored.
  function parseList(value: string): string[] {
    const seen = new Set<string>();
    for (const line of String(value || "").split(/\r?\n/)) {
      const pattern = line.trim();
      if (!pattern || pattern.startsWith("#")) continue;
      if (/\s/.test(pattern)) {
        throw new Error(`Patterns cannot contain spaces: ${pattern}`);
      }
      if (!compilePattern(pattern)) {
        throw new Error(
          `Not a usable URLPattern: ${pattern}. Use a full pattern such as *://example.com/*.`,
        );
      }
      seen.add(pattern);
    }
    return [...seen];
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
    return {
      serverUrl: parseServer(),
      apiKey: apiKey.trim(),
      autoCapture: auto,
      mode,
      allowlist: parseList(allowlist),
      blocklist: parseList(blocklist),
      minChars: numberField(
        "Minimum characters",
        minChars,
        0,
        1_000_000,
        DEFAULT_SETTINGS.minChars,
      ),
      decisions,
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
    };
  }

  function fill(settings: Settings): void {
    server = settings.serverUrl || DEFAULT_SETTINGS.serverUrl;
    apiKey = settings.apiKey || "";
    auto = settings.autoCapture;
    mode = settings.mode;
    allowlist = (settings.allowlist || []).join("\n");
    blocklist = (settings.blocklist || []).join("\n");
    minChars = String(settings.minChars);
    decisions = settings.decisions !== false;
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
    if (settings.mode === "allowlist" && !settings.allowlist.length) {
      notes.push(
        "The allowlist is empty, so nothing will be captured automatically.",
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
            "the API key was rejected — create a new one in mem2 → Keys",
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
    mode = DEFAULT_SETTINGS.mode;
    allowlist = DEFAULT_SETTINGS.allowlist.join("\n");
    blocklist = DEFAULT_SETTINGS.blocklist.join("\n");
    minChars = String(DEFAULT_SETTINGS.minChars);
    decisions = DEFAULT_SETTINGS.decisions !== false;
    delaySeconds = String(DEFAULT_SETTINGS.delaySeconds);
    recaptureMinutes = String(DEFAULT_SETTINGS.recaptureMinutes);
    setStatus("Default filters restored; press Save to apply them.");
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
      version: 2,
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
    // An API key is profile-specific; never replace the working one with a blank
    // or exported placeholder. Drop the legacy `token` name from old exports.
    const merged: any = { ...current, ...incoming, apiKey: current.apiKey };
    delete merged.token;
    await saveSettings(merged as Settings);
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

  function openKeys(): void {
    try {
      const serverUrl = parseServer();
      chrome.tabs.create({ url: `${serverUrl}/keys` }, () => {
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
        Create one in mem2 under <strong>Keys</strong>. The key can capture and
        search; it cannot manage other keys.
      </span>
    </label>

    <div class="actions">
      <button onclick={() => guard(save)}>Save</button>
      <button class="secondary" onclick={() => guard(test)}>
        Test connection
      </button>
      <button class="secondary" type="button" onclick={openKeys}>
        Open Keys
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

    <label class="check">
      <input type="checkbox" bind:checked={decisions} />
      <span>
        Ask the server's decision model about borderline pages
        <span class="meta">
          — sends only the page URL, title and readability numbers; the page
          text stays in this browser unless it is captured.
        </span>
      </span>
    </label>

    <fieldset class="choice">
      <legend>Which pages?</legend>

      <label class="check">
        <input type="radio" bind:group={mode} value="all" />
        <span>
          Everything except the blocklist
          <span class="meta">— good for a personal browser.</span>
        </span>
      </label>

      <label class="check">
        <input type="radio" bind:group={mode} value="allowlist" />
        <span>
          Only the allowlist
          <span class="meta">— quieter and more predictable.</span>
        </span>
      </label>
    </fieldset>

    <label>
      Allowlist
      <textarea
        rows="4"
        spellcheck="false"
        placeholder="*://example.com/*&#10;*://*.example.com/*"
        bind:value={allowlist}
      ></textarea>
    </label>

    <label>
      Blocklist
      <textarea
        rows="5"
        spellcheck="false"
        placeholder="*://mail.google.com/*&#10;*://*.bank.example/*"
        bind:value={blocklist}
      ></textarea>
    </label>

    <p class="hint">
      One URLPattern per line, for example <code>*://example.com/*</code>. Add
      <code>*://*.example.com/*</code> to cover subdomains. Blocklist entries win
      over the allowlist. The mem2 server itself and private/local addresses are
      always skipped.
    </p>

    <div class="grid">
      <label>
        Minimum characters
        <input
          type="number"
          min="0"
          step="100"
          value={minChars}
          oninput={(event) => (minChars = event.currentTarget.value)}
        />
        <span class="hint">Shorter pages are skipped; 0 disables the check.</span>
      </label>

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

    <div class="actions">
      <button onclick={() => guard(save)}>Save filters</button>
      <button class="secondary" onclick={resetFilters}>Reset filters</button>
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
      Move your filters, connection settings and site registries to another
      browser profile. The API key is never included in an export.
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
      a blocked page is never read, and only pages that pass the filters are sent
      to your server.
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
