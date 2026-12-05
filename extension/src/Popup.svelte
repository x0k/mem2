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
  let auto = $derived(page ? autoLine(page) : ["", ""]);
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
        info.authError || "API key revoked or invalid — open mem2 → Keys"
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

  function autoLine(entry: Preview): [string, string] {
    if (!entry.autoCapture) {
      return ["Automatic capture is off.", "off"];
    }
    if (!entry.auto.allowed) {
      return [`Automatic capture skips this page: ${entry.auto.reason}.`, "off"];
    }
    if (entry.seen) {
      return ["Already captured in the current recapture window.", "ok"];
    }
    if (entry.quality && !entry.quality.ok) {
      return [`Automatic capture skips this page: ${entry.quality.reason}.`, "off"];
    }
    if (entry.skip) {
      return [
        `Automatic capture skipped this page: ${entry.skip.reason}.`,
        "off",
      ];
    }
    return ["Automatic capture is on and this page qualifies.", "ok"];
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
      text = `skipped by the “${entry.policy.registry}” site registry`;
    } else if (rule.mode === "allowlist") {
      text = "not on the allowlist";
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

  function openKeys(): void {
    if (serverUrl) chrome.tabs.create({ url: `${serverUrl}/keys` });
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
            "API key revoked or invalid — open mem2 → Keys and save a new one.",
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
          "API key revoked or invalid — open mem2 → Keys and save a new one.",
        "err",
      );
    } else if (status.apiKeySet) {
      setStatus(
        `Connected to ${serverUrl} · automatic capture ${
          status.autoCapture ? "on" : "off"
        }`,
        "ok",
      );
    } else {
      setStatus(
        "No API key set. Create one in mem2 → Keys, then add it in Settings.",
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
  <strong>◈ mem2</strong>
  <button
    class="link-button"
    type="button"
    onclick={openSettings}>Settings</button
  >
</header>

<p class="meta {statusKind}">{statusText}</p>

<main>
  <p class="auto {auto[1]}">{auto[0]}</p>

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

  <div class="actions">
    <button disabled={busy || pageChars === 0} onclick={() => void run("page")}>
      Capture now
    </button>
    <button
      class="secondary"
      disabled={busy || selectionChars === 0}
      onclick={() => void run("selection")}
    >
      {selectionChars
        ? `Save selection (${selectionChars.toLocaleString()})`
        : "Save selection"}
    </button>
    <button
      class="secondary"
      type="button"
      disabled={busy || pageChars === 0}
      onclick={() => void runHighlight()}>Highlight page</button
    >
  </div>

  <p class="status {resultKind}">{resultText}</p>

  {#if queue && queue.count > 0}
    <p class="meta">
      <span>{queueText(queue)}</span> ·
      <button
        class="link-button"
        type="button"
        onclick={() => void drainOutbox()}>Retry now</button
      >
    </p>
  {/if}

  {#if last}
    <section class="last">
      <h2>Last capture</h2>
      <p class="meta {lastInfo.kind}">{lastInfo.text}</p>
    </section>
  {/if}

  {#if showOpen}
    <p class="meta">
      <button class="link-button" type="button" onclick={openMem2}>
        Open mem2</button
      >
      ·
      <button class="link-button" type="button" onclick={openKeys}>
        Keys</button
      >
    </p>
  {/if}
</main>
