<script lang="ts">
  import { onMount } from "svelte";

  import { icons } from "./icons";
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

  const SettingsIcon = icons.settings;
  const LinkIcon = icons.link;
  const PreviewIcon = icons.preview;
  const ShieldIcon = icons.privacy;
  const ClockIcon = icons.clock;
  const SaveIcon = icons.save;
  const SelectionIcon = icons.selection;
  const HighlightIcon = icons.highlight;
  const RetryIcon = icons.reset;
  const ExternalIcon = icons.external;
  const CheckIcon = icons.check;
  const FailedIcon = icons.failed;
  const LoaderIcon = icons.loading;
  const ChevronDownIcon = icons.down;
  const ChevronUpIcon = icons.up;

  interface PageBadge {
    label: string;
    tone?: "ok" | "warn";
    title?: string;
  }

  let tabId: number | null = $state(null);
  let serverUrl = $state("");
  let busy = $state(false);
  let page = $state<Preview | null>(null);
  let queue = $state<QueueInfo | null>(null);
  let last = $state<LastCapture | null>(null);
  let showOpen = $state(false);
  let previewOpen = $state(false);

  let statusText = $state("Connecting…");
  let statusKind = $state("");
  let resultText = $state("");
  let resultKind = $state("");

  let pageChars = $derived(page?.chars || 0);
  let selectionChars = $derived(page?.selectionChars || 0);
  let showSite = $derived(Boolean(page?.rule?.host));
  let titleText = $derived(page ? page.title || "Untitled page" : "Reading the page…");
  let auto = $derived(page ? autoLine(page) : { label: "Reading the page…", detail: "", kind: "" });
  // The connection strip already explains a missing server, key or permission.
  // The callout is only for the page itself, so it does not repeat that error.
  let showCallout = $derived(Boolean(page) && statusKind !== "err");
  let sizeDetail = $derived(page ? sizeLine(page) : "");
  let ruleText = $derived(page ? describeRule(page) : "");
  let ruleNote = $derived(page ? ruleText.replace(`${page.rule.host}: `, "") : "");
  let previewText = $derived(page?.preview || "(no readable text)");
  let lastInfo = $derived(last ? lastLine(last) : { text: "", kind: "" });
  let lastTone = $derived(last?.error ? "err" : last?.queued ? "queued" : "ok");
  let siteMode = $derived(page?.rule?.allowedBy ? "allow" : page?.rule?.blockedBy ? "block" : "");
  let badges = $derived.by((): PageBadge[] => {
    if (!page) return [];
    const items: PageBadge[] = [{ label: `${page.chars.toLocaleString()} chars` }];
    if (page.quality) {
      items.push({
        label: page.quality.ok ? "Readable" : "Low quality",
        tone: page.quality.ok ? "ok" : "warn",
        title: page.quality.reason,
      });
    }
    if (page.youtube) {
      const language = page.youtube.language ? ` ${page.youtube.language}` : "";
      const automatic = page.youtube.automatic ? " (auto)" : "";
      items.push({
        label: page.youtube.transcript ? `Transcript${language}${automatic}` : "No transcript",
        tone: page.youtube.transcript ? "ok" : "warn",
        title: page.youtube.error,
      });
    }
    if (page.seen) {
      items.push({
        label: "In this visit bucket",
        title: "This page was already encountered in the current visit bucket",
      });
    }
    if (page.truncated) {
      items.push({
        label: "Truncated",
        tone: "warn",
        title: "The page is longer than the capture limit",
      });
    }
    return items;
  });

  function send<K extends keyof ResponseMap>(message: MessageOf<K>): Promise<ResponseMap[K]> {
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
      return `${count} capture${count === 1 ? "" : "s"} waiting · ${
        info.authError || "API key revoked or invalid — open mem2 → Settings → API keys"
      }`;
    }
    const next = info.nextAt ? ` · next try ${timeUntil(info.nextAt)}` : "";
    return `${count} capture${count === 1 ? "" : "s"} waiting to sync${next}`;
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
    const saved = entry.queued ? "queued" : entry.status === "updated" ? "updated" : "saved";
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
    if (rule.allowedBy && rule.blockedBy) {
      text = `allowed by “${rule.allowedBy}” (overrides “${rule.blockedBy}”)`;
    } else if (rule.allowedBy) {
      text = `allowed by “${rule.allowedBy}”`;
    } else if (rule.blockedBy) {
      text = `blocked by “${rule.blockedBy}”`;
    } else if (entry.policy && entry.policy.action === "manual") {
      text = `skipped by the “${entry.policy.registry}” site list`;
    } else if (entry.auto.allowed) {
      text = "no site rule — captured by default";
    } else {
      text = "no site rule — not captured automatically";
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
        setResult("Saved to the outbox — it will sync when the server is reachable.", "ok");
      } else {
        const saved = result.status === "updated" ? "Updated" : "Saved";
        const chunks = `${result.chunk_count} chunk${result.chunk_count === 1 ? "" : "s"}`;
        const truncated = result.truncated ? " · truncated to fit the body limit" : "";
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
            ? `Synced ${response.drained} queued capture${response.drained === 1 ? "" : "s"}.`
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
      setStatus("The extension has no access to web pages. Check its site access.", "err");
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

<header class="topbar">
  <div class="brand">
    <span class="brand-mark" aria-hidden="true">m2</span>
    <span class="brand-name">
      <strong>mem2</strong>
      <span>Capture</span>
    </span>
  </div>
  <button
    class="icon-button"
    type="button"
    onclick={openSettings}
    title="Extension settings"
    aria-label="Extension settings"
  >
    <SettingsIcon class="icon-sm" aria-hidden="true" />
  </button>
</header>

<main>
  <div class="connection {statusKind}" role="status">
    {#if statusKind === "ok"}
      <CheckIcon class="icon-sm" aria-hidden="true" />
    {:else if statusKind === "err"}
      <FailedIcon class="icon-sm" aria-hidden="true" />
    {:else}
      <LoaderIcon class="icon-sm spin" aria-hidden="true" />
    {/if}
    <span class="connection-text">{statusText}</span>
    {#if statusKind === "err"}
      <button class="connection-action" type="button" onclick={openSettings}>Settings</button>
    {/if}
  </div>

  <section class="page">
    <p class="eyebrow">Current page</p>
    <h1>{titleText}</h1>
    {#if page?.url}
      <p class="url" title={page.url}>
        <LinkIcon class="icon-sm" aria-hidden="true" />
        <span>{page.url}</span>
      </p>
    {/if}
    {#if badges.length > 0}
      <div class="chips" title={sizeDetail}>
        {#each badges as badge, index (index)}
          <span class="chip {badge.tone ?? ''}" title={badge.title}>{badge.label}</span>
        {/each}
      </div>
    {/if}
  </section>

  {#if showCallout}
    <div class="callout {auto.kind}">
      <span class="callout-dot" aria-hidden="true"></span>
      <div class="callout-copy">
        <strong>{auto.label}</strong>
        {#if auto.detail}<span>{auto.detail}</span>{/if}
      </div>
    </div>
  {/if}

  <section class="preview-block">
    <button
      class="preview-head"
      type="button"
      aria-expanded={previewOpen}
      aria-controls="page-preview"
      onclick={() => (previewOpen = !previewOpen)}
    >
      <span class="preview-title">
        <PreviewIcon class="icon-sm" aria-hidden="true" />
        Page preview
      </span>
      <span class="preview-toggle">
        {previewOpen ? "Hide" : "Show"}
        {#if previewOpen}
          <ChevronUpIcon class="icon-sm" aria-hidden="true" />
        {:else}
          <ChevronDownIcon class="icon-sm" aria-hidden="true" />
        {/if}
      </span>
    </button>
    <div id="page-preview" class={{ "preview-body": true, open: previewOpen }}>
      <pre>{previewText}</pre>
    </div>
  </section>

  {#if showSite}
    <section class="site">
      <div class="site-head">
        <span class="site-host" title={ruleText}>
          <ShieldIcon class="icon-sm" aria-hidden="true" />
          <strong>{page?.rule?.host}</strong>
        </span>
        <div class="segmented" role="group" aria-label="Automatic capture on this site">
          <button
            type="button"
            class={{ active: siteMode === "allow" }}
            aria-pressed={siteMode === "allow"}
            onclick={() => void setRule("allow")}
            title="Always capture this site automatically"
          >
            Allow
          </button>
          <button
            type="button"
            class={{ active: siteMode === "block" }}
            aria-pressed={siteMode === "block"}
            onclick={() => void setRule("block")}
            title="Never capture this site automatically"
          >
            Block
          </button>
        </div>
      </div>
      <p class="site-note">{ruleNote}</p>
    </section>
  {/if}

  <section class="actions">
    <button
      class="primary-action"
      disabled={busy || pageChars === 0}
      onclick={() => void run("page")}
    >
      <SaveIcon class="icon-sm" aria-hidden="true" />
      Capture page
    </button>
    <div class="action-row">
      <button
        class="secondary-action"
        disabled={busy || selectionChars === 0}
        onclick={() => void run("selection")}
        title={selectionChars
          ? "Save the selected text as a note"
          : "Select text on the page first"}
      >
        <SelectionIcon class="icon-sm" aria-hidden="true" />
        <span
          >{selectionChars
            ? `Save selection (${selectionChars.toLocaleString()})`
            : "Save selection"}</span
        >
      </button>
      <button
        class="secondary-action"
        type="button"
        disabled={busy || pageChars === 0}
        onclick={() => void runHighlight()}
        title="Mark passages and save them as one note"
      >
        <HighlightIcon class="icon-sm" aria-hidden="true" />
        <span>Highlight</span>
      </button>
    </div>
  </section>

  {#if resultText}
    <div class="result {resultKind}" role="status" aria-live="polite">
      {#if resultKind === "ok"}
        <CheckIcon class="icon-sm" aria-hidden="true" />
      {:else if resultKind === "err"}
        <FailedIcon class="icon-sm" aria-hidden="true" />
      {:else}
        <LoaderIcon class="icon-sm spin" aria-hidden="true" />
      {/if}
      <span>{resultText}</span>
    </div>
  {/if}

  {#if queue && queue.count > 0}
    <div class="queue {queue.authBlocked ? 'err' : ''}">
      <ClockIcon class="icon-sm" aria-hidden="true" />
      <span>{queueText(queue)}</span>
      <button class="inline-action" type="button" onclick={() => void drainOutbox()}>
        <RetryIcon class="icon-sm" aria-hidden="true" />
        Retry
      </button>
    </div>
  {/if}

  {#if last}
    <section class="activity">
      <p class="activity-label">Last capture</p>
      <div class="activity-row {lastTone}">
        {#if lastTone === "err"}
          <FailedIcon class="icon-sm" aria-hidden="true" />
        {:else if lastTone === "queued"}
          <ClockIcon class="icon-sm" aria-hidden="true" />
        {:else}
          <CheckIcon class="icon-sm" aria-hidden="true" />
        {/if}
        <span>{lastInfo.text}</span>
      </div>
    </section>
  {/if}

  {#if showOpen}
    <footer>
      <button class="footer-link" type="button" onclick={openMem2}>
        <ExternalIcon class="icon-sm" aria-hidden="true" />
        Open mem2
      </button>
      <button class="footer-link" type="button" onclick={openWebSettings}>Account</button>
    </footer>
  {/if}
</main>

<style>
  .topbar {
    position: sticky;
    top: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 16px;
    border-bottom: 1px solid var(--line);
    background: color-mix(in srgb, var(--panel) 92%, transparent);
    backdrop-filter: blur(12px);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
  }

  .brand-mark {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    border: 1px solid #343d4e;
    border-radius: 9px;
    background: linear-gradient(145deg, #252b3a, #14171f);
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 6%);
    color: var(--fg);
    font:
      700 11px/1 ui-monospace,
      SFMono-Regular,
      Menlo,
      monospace;
    letter-spacing: 0.02em;
  }

  .brand-name {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.15;
  }

  .brand-name strong {
    font-size: 13px;
    letter-spacing: 0.01em;
  }

  .brand-name span {
    color: var(--dim);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.14em;
    text-transform: uppercase;
  }

  .icon-button {
    display: grid;
    place-items: center;
    flex: none;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 8px;
    background: transparent;
    color: var(--dim);
  }

  .icon-button:not(:disabled):hover {
    border-color: var(--line);
    background: var(--panel-2);
    color: var(--fg);
    filter: none;
  }

  main {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px 16px 16px;
  }

  .connection {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    padding: 7px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--dim);
    font-size: 11px;
    line-height: 1.5;
  }

  .connection-text {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .connection.ok {
    border-color: color-mix(in srgb, var(--ok) 30%, var(--line));
    background: color-mix(in srgb, var(--ok) 5%, var(--panel));
    color: color-mix(in srgb, var(--ok) 70%, var(--dim));
  }

  .connection.err {
    border-color: color-mix(in srgb, var(--err) 32%, var(--line));
    background: color-mix(in srgb, var(--err) 5%, var(--panel));
    color: var(--err);
  }

  .connection-action {
    flex: none;
    padding: 0;
    background: none;
    color: var(--accent);
    font-size: 11px;
    font-weight: 600;
  }

  .connection-action:not(:disabled):hover {
    background: none;
    filter: none;
    text-decoration: underline;
  }

  .page {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .eyebrow {
    margin: 0;
    color: var(--dim);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.14em;
    text-transform: uppercase;
  }

  .page h1 {
    display: -webkit-box;
    overflow: hidden;
    margin: 0;
    font-size: 15px;
    font-weight: 650;
    line-height: 1.35;
    letter-spacing: -0.01em;
    -webkit-box-orient: vertical;
    line-clamp: 3;
    -webkit-line-clamp: 3;
  }

  .url {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    margin: 0;
    color: var(--dim);
    font-size: 11px;
  }

  .url span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin-top: 2px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    padding: 2px 7px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: var(--panel);
    color: var(--dim);
    font-size: 10px;
    font-weight: 500;
    line-height: 1.5;
    white-space: nowrap;
  }

  .chip.ok {
    border-color: color-mix(in srgb, var(--ok) 26%, var(--line));
    color: color-mix(in srgb, var(--ok) 78%, var(--dim));
  }

  .chip.warn {
    border-color: color-mix(in srgb, var(--warn) 26%, var(--line));
    color: var(--warn);
  }

  .callout {
    display: flex;
    gap: 9px;
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--panel);
  }

  .callout-dot {
    flex: none;
    width: 7px;
    height: 7px;
    margin-top: 5px;
    border-radius: 50%;
    background: var(--dim);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--dim) 12%, transparent);
  }

  .callout.ok {
    border-color: color-mix(in srgb, var(--ok) 26%, var(--line));
    background: color-mix(in srgb, var(--ok) 5%, var(--panel));
  }

  .callout.ok .callout-dot {
    background: var(--ok);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--ok) 15%, transparent);
  }

  .callout.ok .callout-copy strong {
    color: var(--ok);
  }

  .callout.skip {
    border-color: color-mix(in srgb, var(--warn) 26%, var(--line));
    background: color-mix(in srgb, var(--warn) 4%, var(--panel));
  }

  .callout.skip .callout-dot {
    background: var(--warn);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--warn) 15%, transparent);
  }

  .callout.skip .callout-copy strong {
    color: var(--warn);
  }

  .callout-copy {
    display: grid;
    gap: 1px;
    min-width: 0;
  }

  .callout-copy strong {
    color: var(--fg);
    font-size: 11.5px;
    font-weight: 600;
  }

  .callout-copy span {
    color: var(--dim);
    font-size: 11px;
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .preview-block {
    overflow: hidden;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--panel);
  }

  .preview-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    width: 100%;
    padding: 8px 10px;
    background: transparent;
    color: var(--dim);
    font-size: 11px;
    font-weight: 500;
  }

  .preview-head:not(:disabled):hover {
    background: var(--panel-2);
    filter: none;
  }

  .preview-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--fg);
    font-weight: 600;
  }

  .preview-toggle {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    color: var(--accent);
    font-size: 10.5px;
  }

  .preview-body {
    position: relative;
    max-height: 82px;
    overflow: hidden;
    transition: max-height 0.18s ease;
  }

  .preview-body.open {
    max-height: 240px;
    overflow: auto;
    scrollbar-color: var(--line) transparent;
    scrollbar-width: thin;
  }

  .preview-body::after {
    position: absolute;
    inset: auto 0 0;
    height: 36px;
    background: linear-gradient(transparent, var(--panel));
    content: "";
    pointer-events: none;
  }

  .preview-body.open::after {
    display: none;
  }

  .preview-body pre {
    margin: 0;
    padding: 0 10px 10px;
    color: var(--dim);
    font:
      10.5px/1.55 ui-monospace,
      SFMono-Regular,
      Menlo,
      monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .site {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: var(--panel);
  }

  .site-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .site-host {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    color: var(--dim);
    font-size: 10.5px;
  }

  .site-host strong {
    overflow: hidden;
    color: var(--fg);
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .segmented {
    display: inline-flex;
    flex: none;
    padding: 2px;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: var(--bg);
  }

  .segmented button {
    padding: 3px 8px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--dim);
    font-size: 10px;
    font-weight: 600;
  }

  .segmented button:not(:disabled):hover {
    background: var(--panel-2);
    color: var(--fg);
    filter: none;
  }

  .segmented button.active {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .site-note {
    margin: 0;
    color: var(--dim);
    font-size: 10px;
    line-height: 1.5;
  }

  .actions {
    display: grid;
    gap: 7px;
  }

  .primary-action {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    width: 100%;
    padding: 10px 14px;
    border-radius: 8px;
    background: var(--accent);
    box-shadow: 0 8px 20px -12px color-mix(in srgb, var(--accent) 80%, transparent);
    color: #0d1117;
    font-size: 12px;
    font-weight: 650;
  }

  .primary-action:disabled {
    box-shadow: none;
  }

  .action-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 7px;
  }

  .secondary-action {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 0;
    padding: 8px 9px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--fg);
    font-size: 11px;
    font-weight: 500;
  }

  .secondary-action:not(:disabled):hover {
    border-color: color-mix(in srgb, var(--accent) 45%, var(--line));
    background: var(--panel-2);
    filter: none;
  }

  .secondary-action span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .result {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--dim);
    font-size: 11px;
    line-height: 1.5;
  }

  .result span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .result.ok {
    border-color: color-mix(in srgb, var(--ok) 30%, var(--line));
    background: color-mix(in srgb, var(--ok) 5%, var(--panel));
    color: color-mix(in srgb, var(--ok) 85%, var(--dim));
  }

  .result.err {
    border-color: color-mix(in srgb, var(--err) 30%, var(--line));
    background: color-mix(in srgb, var(--err) 5%, var(--panel));
    color: var(--err);
  }

  .queue {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    padding: 8px 10px;
    border: 1px solid color-mix(in srgb, var(--warn) 24%, var(--line));
    border-radius: 8px;
    background: color-mix(in srgb, var(--warn) 4%, var(--panel));
    color: var(--warn);
    font-size: 11px;
    line-height: 1.5;
  }

  .queue.err {
    border-color: color-mix(in srgb, var(--err) 30%, var(--line));
    background: color-mix(in srgb, var(--err) 5%, var(--panel));
    color: var(--err);
  }

  .queue span {
    flex: 1;
    min-width: 0;
  }

  .inline-action {
    display: inline-flex;
    align-items: center;
    flex: none;
    gap: 4px;
    padding: 0;
    background: none;
    color: var(--accent);
    font-size: 10.5px;
    font-weight: 600;
  }

  .inline-action:not(:disabled):hover {
    background: none;
    filter: none;
    text-decoration: underline;
  }

  .activity {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .activity-label {
    margin: 0;
    color: var(--dim);
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.13em;
    text-transform: uppercase;
  }

  .activity-row {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    color: var(--dim);
    font-size: 11px;
    line-height: 1.5;
  }

  .activity-row span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .activity-row.ok {
    color: color-mix(in srgb, var(--ok) 70%, var(--dim));
  }

  .activity-row.err {
    color: var(--err);
  }

  .activity-row.queued {
    color: var(--warn);
  }

  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
  }

  .footer-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 0;
    background: none;
    color: var(--accent);
    font-size: 11px;
    font-weight: 500;
  }

  .footer-link:not(:disabled):hover {
    background: none;
    filter: none;
    text-decoration: underline;
  }
</style>
