<script lang="ts">
  import { onMount } from "svelte";
  import type {
    CaptureMode,
    LastCapture,
    MessageOf,
    Preview,
    QueueInfo,
    ResponseMap,
    SiteAction,
    StatusResponse,
  } from "./types";

  let tabId: number | null = $state(null);
  let serverUrl = $state("");
  let busy = $state(false);
  let page = $state<Preview | null>(null);
  let queue = $state<QueueInfo | null>(null);
  let last = $state<LastCapture | null>(null);
  let showOpen = $state(false);

  let statusText = $state("Connecting…");
  let statusKind = $state("");
  let resultText = $state("");
  let resultKind = $state("");

  let pageChars = $derived(page?.chars || 0);
  let selectionChars = $derived(page?.selectionChars || 0);
  let showSite = $derived(Boolean(page?.rule?.host));
  let titleText = $derived(page ? page.title || "Untitled page" : "Reading the page…");
  let auto = $derived(
    page
      ? autoLine(page)
      : { label: "Reading the page…", detail: "", kind: "" },
  );
  // The connection strip already explains a missing server, key or permission.
  // The callout is only for the page itself, so it does not repeat that error.
  let showCallout = $derived(Boolean(page) && statusKind !== "err");
  let sizeDetail = $derived(page ? sizeLine(page) : "");
  let ruleText = $derived(page ? describeRule(page) : "");
  let previewText = $derived(page?.preview || "(no readable text)");
  let lastInfo = $derived(last ? lastLine(last) : { text: "", kind: "" });

  function send<K extends keyof ResponseMap>(
    message: MessageOf<K>,
  ): Promise<ResponseMap[K]> {
    return new Promise((resolve, reject) => {
      chrome.runtime.sendMessage(message as any, (response: any) => {
        const error = chrome.runtime.lastError;
        if (error) {
          reject(new Error(error.message));
        } else if (!response) {
          reject(new Error("The extension worker did not answer."));
        } else if (!response.ok) {
          reject(new Error(response.error || "request failed"));
        } else {
          resolve(response as ResponseMap[K]);
        }
      });
    });
  }

  function setResult(text: string, kind = ""): void {
    resultText = text;
    resultKind = kind;
  }

  function setStatus(text: string, kind = ""): void {
    statusText = text;
    statusKind = kind;
  }

  function timeAgo(at: number | undefined): string {
    if (!at) return "";
    const seconds = Math.max(0, Math.round((Date.now() - at) / 1000));
    if (seconds < 60) return "just now";
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return `${minutes}m ago`;
    const hours = Math.round(minutes / 60);
    if (hours < 24) return `${hours}h ago`;
    return `${Math.round(hours / 24)}d ago`;
  }

  function timeUntil(at: number | null | undefined): string {
    if (!at) return "";
    const seconds = Math.max(0, Math.round((at - Date.now()) / 1000));
    if (seconds < 60) return "in under a minute";
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return `in ${minutes}m`;
    const hours = Math.round(minutes / 60);
    return `in ${hours}h`;
  }

  function queueText(info: QueueInfo): string {
    const count = Number(info.count) || 0;
    if (info.authBlocked) {
      return `${count} capture${
        count === 1 ? "" : "s"
      } waiting · ${
        info.authError || "API key revoked or invalid — open mem2 → Settings → API keys"
      }`;
    }
    const next = info.nextAt ? ` · next try ${timeUntil(info.nextAt)}` : "";
    return `${count} capture${
      count === 1 ? "" : "s"
    } waiting to sync${next}`;
  }

  function lastLine(entry: LastCapture): { text: string; kind: string } {
    if (entry.error) {
      return {
        text: `Failed ${timeAgo(entry.at)}: ${entry.error}`,
        kind: "err",
      };
    }

    const kind =
      entry.mode === "auto"
        ? "Automatic"
        : entry.mode === "retry"
          ? "Outbox"
          : entry.mode === "highlights"
            ? "Highlights"
            : "Manual";
    const saved = entry.queued
      ? "queued"
      : entry.status === "updated"
        ? "updated"
        : "saved";
    const chunks =
      !entry.queued && typeof entry.chunks === "number"
        ? ` · ${entry.chunks} chunk${entry.chunks === 1 ? "" : "s"}`
        : "";
    const title = entry.title ? ` · ${entry.title}` : "";
    const suffix = entry.queued ? " · waiting to sync" : "";
    return {
      text: `${kind} ${saved} ${timeAgo(entry.at)}${title}${chunks}${suffix}`,
      kind: "",
    };
  }

  function autoLine(entry: Preview): {
    label: string;
    detail: string;
    kind: string;
  } {
    if (!entry.configured) {
      return {
        label: "Not connected",
        detail: "Capture is paused until a server is configured.",
        kind: "off",
      };
    }
    if (!entry.hasPermission) {
      return {
        label: "No page access",
        detail: "Capture is paused until the extension can read pages.",
        kind: "off",
      };
    }
    if (!entry.apiKeySet) {
      return {
        label: "No API key",
        detail: "Capture is paused until a key is configured.",
        kind: "off",
      };
    }
    if (!entry.autoCapture) {
      return {
        label: "Automatic capture is off",
        detail: "Manual capture still works from the buttons below.",
        kind: "off",
      };
    }
    if (!entry.auto.allowed) {
      return {
        label: "Not capturing this page",
        detail: entry.auto.reason || "not eligible for automatic capture",
        kind: "skip",
      };
    }
    return {
      label: "Will capture this page",
      detail: "Automatic capture is on and this page passed the local rules.",
      kind: "ok",
    };
  }

  function sizeLine(entry: Preview): string {
    let detail = `${entry.chars.toLocaleString()} characters`;
    if (entry.quality) {
      detail += entry.quality.ok ? " · readable" : " · low quality";
    }
    if (entry.youtube) {
      const language = entry.youtube.language
        ? `: ${entry.youtube.language}${entry.youtube.automatic ? " (auto)" : ""}`
        : "";
      detail += entry.youtube.transcript
        ? ` · transcript${language}`
        : ` · no transcript${entry.youtube.error ? ` (${entry.youtube.error})` : ""}`;
    }
    if (entry.truncated) detail += " · will be truncated";
    return detail;
  }

  function describeRule(entry: Preview): string {
    const rule = entry.rule;
    let text: string;
    if (rule.blockedBy) {
      text = `blocked by “${rule.blockedBy}”`;
    } else if (rule.allowedBy) {
      text = `allowed by “${rule.allowedBy}”`;
    } else if (entry.policy && entry.policy.action === "manual") {
      text = `skipped by the “${entry.policy.registry}” site list`;
    } else {
      text = "eligible for automatic capture";
    }
    return `${rule.host}: ${text}.`;
  }

  function renderQueue(info: QueueInfo | null | undefined): void {
    queue = info || null;
  }

  function renderLast(entry: LastCapture | null): void {
    last = entry;
  }

  function renderPreview(entry: Preview): void {
    page = entry;
    renderQueue(entry.queue);
    renderLast(entry.last);
    if ((entry.chars || 0) === 0) {
      setResult("This page has no readable text.", "err");
    }
  }

  function openSettings(): void {
    chrome.runtime.openOptionsPage();
  }

  function openMem2(): void {
    if (serverUrl) chrome.tabs.create({ url: serverUrl });
  }

  function openWebSettings(): void {
    if (serverUrl) chrome.tabs.create({ url: `${serverUrl}/account` });
  }

  async function run(mode: CaptureMode): Promise<void> {
    const id = tabId;
    if (busy || id === null) return;
    busy = true;
    setResult(mode === "page" ? "Capturing page…" : "Saving selection…", "");
    try {
      const response = await send({ type: "capture", tabId: id, mode });
      const result = response.result;
      if (result.queued) {
        setResult(
          "Saved to the outbox — it will sync when the server is reachable.",
          "ok",
        );
      } else {
        const saved = result.status === "updated" ? "Updated" : "Saved";
        const chunks = `${result.chunk_count} chunk${
          result.chunk_count === 1 ? "" : "s"
        }`;
        const truncated = result.truncated
          ? " · truncated to fit the body limit"
          : "";
        setResult(`${saved} · ${chunks}${truncated}`, "ok");
      }
      showOpen = true;

      try {
        const status = await send({ type: "status" });
        renderLast(status.last);
        renderQueue(status);
      } catch (_) {
        // The capture succeeded; a failure to refresh the summary is harmless.
      }
    } catch (error) {
      setResult(String((error as Error).message || error), "err");
    } finally {
      busy = false;
    }
  }

  async function runHighlight(): Promise<void> {
    const id = tabId;
    if (busy || id === null) return;
    busy = true;
    try {
      await send({ type: "highlight", tabId: id });
      window.close();
    } catch (error) {
      setResult(String((error as Error).message || error), "err");
      busy = false;
    }
  }

  async function setRule(action: SiteAction): Promise<void> {
    const id = tabId;
    if (busy || id === null) return;
    busy = true;
    try {
      const response = await send({ type: "site-rule", tabId: id, action });
      if (page) {
        page = {
          ...page,
          auto: response.verdict,
          policy: response.policy,
          rule: response.rule,
        };
        renderPreview(page);
      }
      const allowed = Boolean(response.verdict && response.verdict.allowed);
      const worked = action === "block" ? !allowed : allowed;
      if (worked) {
        setResult(
          action === "block"
            ? "This site will not be captured automatically."
            : "This site will be captured automatically.",
          "ok",
        );
      } else {
        setResult(
          `Rule saved, but automatic capture still skips this page: ${
            response.verdict.reason || "not eligible"
          }.`,
          "err",
        );
      }
    } catch (error) {
      setResult(String((error as Error).message || error), "err");
    } finally {
      busy = false;
    }
  }

  async function drainOutbox(): Promise<void> {
    if (busy) return;
    busy = true;
    setResult("Retrying queued captures…", "");
    try {
      const response = await send({ type: "queue-drain" });
      renderQueue(response);
      if (response.authBlocked) {
        setResult(
          response.authError ||
            "API key revoked or invalid — open mem2 → Settings → API keys and save a new one.",
          "err",
        );
      } else {
        setResult(
          response.drained
            ? `Synced ${response.drained} queued capture${
                response.drained === 1 ? "" : "s"
              }.`
            : "Nothing could be synced yet; it will retry automatically.",
          response.drained ? "ok" : "",
        );
      }
      if (response.drained) {
        try {
          const status = await send({ type: "status" });
          renderLast(status.last);
        } catch (_) {
          // The sync succeeded; a stale summary is harmless.
        }
      }
    } catch (error) {
      setResult(String((error as Error).message || error), "err");
    } finally {
      busy = false;
    }
  }

  async function init(): Promise<void> {
    const [tab] = await chrome.tabs.query({
      active: true,
      currentWindow: true,
    });
    tabId = tab && Number.isInteger(tab.id) ? (tab.id as number) : null;
    if (tabId === null) {
      setStatus("No active tab.", "err");
      setResult("Open a normal web page and try again.", "err");
      return;
    }

    let status: StatusResponse;
    try {
      status = await send({ type: "status" });
    } catch (error) {
      setStatus(String((error as Error).message || error), "err");
      return;
    }

    serverUrl = status.serverUrl || "";
    renderQueue(status);
    if (!status.configured) {
      setStatus("Set the mem2 server URL in Settings first.", "err");
      return;
    }
    if (!status.hasPermission) {
      setStatus(
        "The extension has no access to web pages. Check its site access.",
        "err",
      );
      setResult("Allow access on http(s) pages and reopen this popup.", "err");
      renderLast(status.last);
      return;
    }
    if (status.authBlocked) {
      setStatus(
        status.authError ||
          "API key revoked or invalid — open mem2 → Settings → API keys and save a new one.",
        "err",
      );
    } else if (status.apiKeySet) {
      setStatus(`Connected to ${serverUrl}`, "ok");
    } else {
      setStatus(
        "No API key set. Create one in mem2 → Settings → API keys, then add it here.",
        "err",
      );
    }
    showOpen = true;

    try {
      const response = await send({ type: "preview", tabId });
      renderPreview(response.preview);
    } catch (error) {
      setStatus("This page cannot be read by the extension.", "err");
      setResult(String((error as Error).message || error), "err");
      renderLast(status.last);
    }
  }

  onMount(() => {
    init().catch((error) => {
      setStatus(String((error as Error).message || error), "err");
    });
  });
</script>

<header>
  <strong>◈ mem2 Capture</strong>
  <button
    class="link-button"
    type="button"
    onclick={openSettings}>Settings</button
  >
</header>

<main>
  <p class="connection {statusKind}">{statusText}</p>

  {#if showCallout}
    <div class="callout {auto.kind}">
      <span class="callout-dot" aria-hidden="true"></span>
      <div class="callout-copy">
        <strong>{auto.label}</strong>
        {#if auto.detail}<span>{auto.detail}</span>{/if}
      </div>
    </div>
  {/if}

  <h1>{titleText}</h1>
  <p class="url" title={page?.url || ""}>{page?.url || ""}</p>
  <p class="meta">{sizeDetail}</p>
  <pre class="preview">{previewText}</pre>

  {#if showSite}
    <section class="site">
      <p class="meta">{ruleText}</p>
      <div class="actions compact">
        <button
          class="secondary"
          type="button"
          onclick={() => void setRule("allow")}>Always allow</button
        >
        <button
          class="secondary"
          type="button"
          onclick={() => void setRule("block")}>Never capture</button
        >
      </div>
    </section>
  {/if}

  <section class="capture-actions">
    <button
      class="primary"
      disabled={busy || pageChars === 0}
      onclick={() => void run("page")}
    >
      Capture now
    </button>
    <div class="action-row">
      <button
        class="secondary"
        disabled={busy || selectionChars === 0}
        onclick={() => void run("selection")}
        title={selectionChars
          ? "Save the selected text as a note"
          : "Select text on the page first"}
      >
        {selectionChars
          ? `Save selection (${selectionChars.toLocaleString()})`
          : "Save selection"}
      </button>
      <button
        class="secondary"
        type="button"
        disabled={busy || pageChars === 0}
        onclick={() => void runHighlight()}
        title="Mark passages and save them as one note"
      >
        Highlight page
      </button>
    </div>
  </section>

  {#if resultText}
    <p class="status {resultKind}" role="status">{resultText}</p>
  {/if}

  {#if queue && queue.count > 0}
    <div class="queue-row">
      <span>{queueText(queue)}</span>
      <button
        class="link-button"
        type="button"
        onclick={() => void drainOutbox()}>Retry now</button
      >
    </div>
  {/if}

  {#if last}
    <section class="last">
      <h2>Last capture</h2>
      <p class="meta {lastInfo.kind}">{lastInfo.text}</p>
    </section>
  {/if}

  {#if showOpen}
    <footer class="popup-footer">
      <button class="link-button" type="button" onclick={openMem2}>
        Open mem2</button
      >
      <button class="link-button" type="button" onclick={openWebSettings}>
        Account</button
      >
    </footer>
  {/if}
</main>

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }

  header strong {
    letter-spacing: 0.02em;
  }

  main {
    padding: 14px 16px 18px;
  }

  .url {
    margin: 0 0 4px;
    color: var(--dim);
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .connection {
    margin: 0 0 10px;
    color: var(--dim);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .connection.err {
    padding: 8px 10px;
    border: 1px solid #5c2e2e;
    border-radius: 7px;
    background: var(--panel);
    color: var(--err);
  }

  .callout {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    margin: 0 0 12px;
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--dim);
    font-size: 12px;
  }

  .callout-dot {
    flex: none;
    width: 8px;
    height: 8px;
    margin-top: 4px;
    border-radius: 50%;
    background: var(--dim);
  }

  .callout.ok {
    border-color: #2e5c37;
  }

  .callout.ok .callout-dot {
    background: var(--ok);
  }

  .callout.ok strong {
    color: var(--ok);
  }

  .callout.skip {
    border-color: #5c4a2e;
  }

  .callout.skip .callout-dot {
    background: #e0b45c;
  }

  .callout-copy {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .callout-copy strong {
    color: var(--fg);
    font-size: 12px;
    font-weight: 600;
  }

  .callout-copy span {
    overflow-wrap: anywhere;
  }

  .preview {
    max-height: 190px;
    overflow: auto;
    margin: 10px 0 14px;
    padding: 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--dim);
    font:
      12px/1.5 ui-monospace,
      SFMono-Regular,
      Menlo,
      monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .actions.compact {
    margin-top: 6px;
  }

  .actions.compact button {
    padding: 6px 10px;
    font-size: 12px;
  }

  /* Popup actions: one primary action, then two equal secondary buttons. The
     full-width primary keeps the main action from being lost in a wrapped row. */
  .capture-actions {
    display: grid;
    gap: 8px;
    margin-top: 14px;
  }

  .capture-actions .primary {
    width: 100%;
    padding: 10px 14px;
  }

  .action-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .action-row button {
    min-width: 0;
    padding: 8px 10px;
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .site {
    margin: 10px 0 12px;
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
  }

  .site .meta {
    margin: 0;
  }

  .site .actions.compact {
    display: grid;
    grid-template-columns: 1fr 1fr;
  }

  .site .actions.compact button {
    min-width: 0;
    padding: 6px 8px;
    font-size: 12px;
  }

  .status {
    min-height: 0;
    margin: 10px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: var(--panel);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .status.ok {
    border-color: #2e5c37;
  }

  .status.err {
    border-color: #5c2e2e;
  }

  .queue-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    margin: 10px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: var(--panel);
    color: var(--dim);
    font-size: 12px;
  }

  .queue-row span {
    min-width: 0;
  }

  .popup-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 16px;
    padding-top: 12px;
    border-top: 1px solid var(--line);
  }

  .popup-footer .link-button {
    font-size: 12px;
  }

  .last {
    margin-top: 14px;
    padding: 10px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
  }

  .last h2 {
    margin: 0 0 4px;
    font-size: 12px;
    color: var(--dim);
    font-weight: 600;
  }

  .last .meta {
    margin: 0;
  }

  .ok {
    color: var(--ok);
  }

  .err {
    color: var(--err);
  }
</style>
