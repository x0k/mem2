<script lang="ts">
  import {
    Button,
    IconButton,
    LanguageToggle,
    SegmentedControl,
    Spinner,
    ThemeToggle,
  } from "mem2-ui";
  import { onMount } from "svelte";

  import { icons } from "./icons";
  import { m } from "./paraglide/messages.js";
  import { getLocale } from "./paraglide/runtime.js";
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

  let statusText = $state<string>(m.popup_connecting());
  let statusKind = $state("");
  let resultText = $state("");
  let resultKind = $state("");

  let pageChars = $derived(page?.chars || 0);
  let selectionChars = $derived(page?.selectionChars || 0);
  let showSite = $derived(Boolean(page?.rule?.host));
  let titleText = $derived(page ? page.title || m.popup_untitled_page() : m.popup_reading_page());
  let auto = $derived(
    page ? autoLine(page) : { label: m.popup_reading_page(), detail: "", kind: "" },
  );
  // The connection strip already explains a missing server, key or permission.
  // The callout is only for the page itself, so it does not repeat that error.
  let showCallout = $derived(Boolean(page) && statusKind !== "err");
  let sizeDetail = $derived(page ? sizeLine(page) : "");
  let ruleText = $derived(page ? describeRule(page) : "");
  let ruleNote = $derived(page ? `${describeRuleBody(page)}.` : "");
  let previewText = $derived(page?.preview || m.popup_no_readable_text());
  let lastInfo = $derived(last ? lastLine(last) : { text: "", kind: "" });
  let lastTone = $derived(last?.error ? "err" : last?.queued ? "queued" : "ok");
  let siteMode = $derived(page?.rule?.allowedBy ? "allow" : page?.rule?.blockedBy ? "block" : "");
  let badges = $derived.by((): PageBadge[] => {
    if (!page) return [];
    const items: PageBadge[] = [{ label: m.popup_chars_badge({ count: page.chars }) }];
    if (page.quality) {
      items.push({
        label: page.quality.ok ? m.popup_readable() : m.popup_low_quality(),
        tone: page.quality.ok ? "ok" : "warn",
        title: page.quality.reason,
      });
    }
    if (page.youtube) {
      const language = page.youtube.language ? ` ${page.youtube.language}` : "";
      const automatic = page.youtube.automatic ? m.popup_auto_suffix() : "";
      items.push({
        label: page.youtube.transcript
          ? m.popup_transcript_badge({ language, automatic })
          : m.popup_no_transcript(),
        tone: page.youtube.transcript ? "ok" : "warn",
        title: page.youtube.error,
      });
    }
    if (page.seen) {
      items.push({
        label: m.popup_in_visit_bucket(),
        title: m.popup_in_visit_bucket_title(),
      });
    }
    if (page.truncated) {
      items.push({
        label: m.popup_truncated_badge(),
        tone: "warn",
        title: m.popup_truncated_title(),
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
          reject(new Error(m.popup_worker_no_answer()));
        } else if (!response.ok) {
          reject(new Error(response.error || m.popup_request_failed()));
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
    if (seconds < 60) return m.popup_just_now();
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return m.popup_minutes_ago({ count: minutes });
    const hours = Math.round(minutes / 60);
    if (hours < 24) return m.popup_hours_ago({ count: hours });
    return m.popup_days_ago({ count: Math.round(hours / 24) });
  }

  function timeUntil(at: number | null | undefined): string {
    if (!at) return "";
    const seconds = Math.max(0, Math.round((at - Date.now()) / 1000));
    if (seconds < 60) return m.popup_in_under_a_minute();
    const minutes = Math.round(seconds / 60);
    if (minutes < 60) return m.popup_in_minutes({ count: minutes });
    const hours = Math.round(minutes / 60);
    return m.popup_in_hours({ count: hours });
  }

  function queueText(info: QueueInfo): string {
    const count = Number(info.count) || 0;
    if (info.authBlocked) {
      return m.popup_queue_auth_blocked({
        count,
        error: info.authError || m.popup_api_key_invalid_short(),
      });
    }
    const next = info.nextAt ? m.popup_queue_next_try({ time: timeUntil(info.nextAt) }) : "";
    return m.popup_queue_waiting_sync({ count, next });
  }

  function lastLine(entry: LastCapture): { text: string; kind: string } {
    if (entry.error) {
      return {
        text: m.popup_last_failed({ time: timeAgo(entry.at), error: entry.error }),
        kind: "err",
      };
    }

    const kind =
      entry.mode === "auto"
        ? m.popup_last_kind_automatic()
        : entry.mode === "retry"
          ? m.popup_last_kind_outbox()
          : entry.mode === "highlights"
            ? m.popup_last_kind_highlights()
            : m.popup_last_kind_manual();
    const details = `${entry.title ? ` · ${entry.title}` : ""}${
      !entry.queued && typeof entry.chunks === "number"
        ? m.popup_last_chunks_suffix({ count: entry.chunks })
        : ""
    }`;
    if (entry.queued) {
      return {
        text: m.popup_last_queued_line({ kind, time: timeAgo(entry.at), details }),
        kind: "",
      };
    }
    const saved =
      entry.status === "updated" ? m.popup_last_updated_word() : m.popup_last_saved_word();
    return {
      text: m.popup_last_line({ kind, saved, time: timeAgo(entry.at), details }),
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
        label: m.popup_auto_not_connected_label(),
        detail: m.popup_auto_not_connected_detail(),
        kind: "off",
      };
    }
    if (!entry.hasPermission) {
      return {
        label: m.popup_auto_no_page_access_label(),
        detail: m.popup_auto_no_page_access_detail(),
        kind: "off",
      };
    }
    if (!entry.apiKeySet) {
      return {
        label: m.popup_auto_no_api_key_label(),
        detail: m.popup_auto_no_api_key_detail(),
        kind: "off",
      };
    }
    if (!entry.autoCapture) {
      return {
        label: m.popup_auto_off_label(),
        detail: m.popup_auto_off_detail(),
        kind: "off",
      };
    }
    if (!entry.auto.allowed) {
      return {
        label: m.popup_auto_not_capturing_label(),
        detail: entry.auto.reason || m.popup_not_eligible_auto(),
        kind: "skip",
      };
    }
    return {
      label: m.popup_auto_will_capture_label(),
      detail: m.popup_auto_will_capture_detail(),
      kind: "ok",
    };
  }

  function sizeLine(entry: Preview): string {
    let detail: string = m.popup_character_count({ count: entry.chars });
    if (entry.quality) {
      detail += entry.quality.ok
        ? m.popup_size_readable_suffix()
        : m.popup_size_low_quality_suffix();
    }
    if (entry.youtube) {
      const language = entry.youtube.language ? `: ${entry.youtube.language}` : "";
      const automatic: string = entry.youtube.automatic ? m.popup_auto_suffix() : "";
      detail += entry.youtube.transcript
        ? m.popup_size_transcript_suffix({ language, automatic })
        : m.popup_size_no_transcript_suffix({
            error: entry.youtube.error ? ` (${entry.youtube.error})` : "",
          });
    }
    if (entry.truncated) detail += m.popup_size_truncated_suffix();
    return detail;
  }

  function describeRuleBody(entry: Preview): string {
    const rule = entry.rule;
    if (rule.allowedBy && rule.blockedBy) {
      return m.popup_rule_allowed_overrides({
        allowedBy: rule.allowedBy,
        blockedBy: rule.blockedBy,
      });
    }
    if (rule.allowedBy) {
      return m.popup_rule_allowed_by({ allowedBy: rule.allowedBy });
    }
    if (rule.blockedBy) {
      return m.popup_rule_blocked_by({ blockedBy: rule.blockedBy });
    }
    if (entry.policy && entry.policy.action === "manual") {
      return m.popup_rule_manual_skipped({ registry: entry.policy.registry });
    }
    if (entry.auto.allowed) {
      return m.popup_rule_default_captured();
    }
    return m.popup_rule_default_not_captured();
  }

  function describeRule(entry: Preview): string {
    return m.popup_rule_host_description({
      host: entry.rule.host,
      text: describeRuleBody(entry),
    });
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
      setResult(m.popup_page_no_readable_text_result(), "err");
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
    setResult(mode === "page" ? m.popup_capturing_page() : m.popup_saving_selection(), "");
    try {
      const response = await send({ type: "capture", tabId: id, mode });
      const result = response.result;
      if (result.queued) {
        setResult(m.popup_saved_to_outbox(), "ok");
      } else {
        const saved =
          result.status === "updated" ? m.popup_result_updated() : m.popup_result_saved();
        const chunks = m.popup_chunks_count({ count: result.chunk_count });
        const truncated = result.truncated ? m.popup_result_truncated_suffix() : "";
        setResult(m.popup_capture_result({ saved, chunks, truncated }), "ok");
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
          action === "block" ? m.popup_site_blocked_result() : m.popup_site_allowed_result(),
          "ok",
        );
      } else {
        setResult(
          m.popup_rule_saved_but_skipped({
            reason: response.verdict.reason || m.popup_not_eligible(),
          }),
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
    setResult(m.popup_retrying_queued(), "");
    try {
      const response = await send({ type: "queue-drain" });
      renderQueue(response);
      if (response.authBlocked) {
        setResult(response.authError || m.popup_api_key_invalid_long(), "err");
      } else {
        setResult(
          response.drained
            ? m.popup_synced_queued({ count: response.drained })
            : m.popup_nothing_synced(),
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
      setStatus(m.popup_no_active_tab(), "err");
      setResult(m.popup_open_normal_page(), "err");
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
      setStatus(m.popup_set_server_url_first(), "err");
      return;
    }
    if (!status.hasPermission) {
      setStatus(m.popup_no_page_access_status(), "err");
      setResult(m.popup_allow_access_reopen(), "err");
      renderLast(status.last);
      return;
    }
    if (status.authBlocked) {
      setStatus(status.authError || m.popup_api_key_invalid_long(), "err");
    } else if (status.apiKeySet) {
      setStatus(m.popup_connected_to({ serverUrl }), "ok");
    } else {
      setStatus(m.popup_no_api_key_set(), "err");
    }
    showOpen = true;

    try {
      const response = await send({ type: "preview", tabId });
      renderPreview(response.preview);
    } catch (error) {
      setStatus(m.popup_page_cannot_be_read(), "err");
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
      <span>{m.options_tab_capture()}</span>
    </span>
  </div>
  <div class="topbar-actions">
    <ThemeToggle />
    <LanguageToggle />
    <IconButton
      size="md"
      onclick={openSettings}
      title={m.popup_extension_settings()}
      aria-label={m.popup_extension_settings()}
    >
      <SettingsIcon class="icon-sm" aria-hidden="true" />
    </IconButton>
  </div>
</header>

<main>
  <div class="connection {statusKind}" role="status">
    {#if statusKind === "ok"}
      <CheckIcon class="icon-sm" aria-hidden="true" />
    {:else if statusKind === "err"}
      <FailedIcon class="icon-sm" aria-hidden="true" />
    {:else}
      <Spinner />
    {/if}
    <span class="connection-text">{statusText}</span>
    {#if statusKind === "err"}
      <Button variant="secondary" size="sm" onclick={openSettings}>{m.popup_settings()}</Button>
    {/if}
  </div>

  <section class="page">
    <p class="eyebrow">{m.popup_current_page()}</p>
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
        {m.popup_page_preview()}
      </span>
      <span class="preview-toggle">
        {previewOpen ? m.popup_hide() : m.popup_show()}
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
        <SegmentedControl
          variant="compact"
          ariaLabel={m.popup_site_auto_aria()}
          value={siteMode === "allow" || siteMode === "block" ? siteMode : undefined}
          onchange={(v) => void setRule(v)}
          options={[
            { value: "allow", label: m.popup_allow(), title: m.popup_allow_title() },
            { value: "block", label: m.popup_block(), title: m.popup_block_title() },
          ]}
        />
      </div>
      <p class="site-note">{ruleNote}</p>
    </section>
  {/if}

  <section class="actions">
    <Button
      variant="primary"
      size="lg"
      class="w-full"
      disabled={busy || pageChars === 0}
      onclick={() => void run("page")}
    >
      <SaveIcon class="icon-sm" aria-hidden="true" />
      {m.popup_capture_page()}
    </Button>
    <div class="action-row">
      <Button
        variant="secondary"
        size="lg"
        class="flex-1"
        disabled={busy || selectionChars === 0}
        onclick={() => void run("selection")}
        title={selectionChars
          ? m.popup_save_selection_note_title()
          : m.popup_select_text_first_title()}
      >
        <SelectionIcon class="icon-sm" aria-hidden="true" />
        <span class="min-w-0 truncate"
          >{selectionChars
            ? m.popup_save_selection_count({
                count: selectionChars.toLocaleString(getLocale()),
              })
            : m.popup_save_selection()}</span
        >
      </Button>
      <Button
        variant="secondary"
        size="lg"
        class="flex-1"
        disabled={busy || pageChars === 0}
        onclick={() => void runHighlight()}
        title={m.popup_highlight_title()}
      >
        <HighlightIcon class="icon-sm" aria-hidden="true" />
        <span>{m.popup_highlight()}</span>
      </Button>
    </div>
  </section>

  {#if resultText}
    <div class="result {resultKind}" role="status" aria-live="polite">
      {#if resultKind === "ok"}
        <CheckIcon class="icon-sm" aria-hidden="true" />
      {:else if resultKind === "err"}
        <FailedIcon class="icon-sm" aria-hidden="true" />
      {:else}
        <Spinner />
      {/if}
      <span>{resultText}</span>
    </div>
  {/if}

  {#if queue && queue.count > 0}
    <div class="queue {queue.authBlocked ? 'err' : ''}">
      <ClockIcon class="icon-sm" aria-hidden="true" />
      <span>{queueText(queue)}</span>
      <Button variant="ghost" size="sm" onclick={() => void drainOutbox()}>
        <RetryIcon class="icon-sm" aria-hidden="true" />
        {m.popup_retry()}
      </Button>
    </div>
  {/if}

  {#if last}
    <section class="activity">
      <p class="activity-label">{m.popup_last_capture_label()}</p>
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
      <Button variant="ghost" size="sm" onclick={openMem2}>
        <ExternalIcon class="icon-sm" aria-hidden="true" />
        {m.options_open_mem2()}
      </Button>
      <Button variant="ghost" size="sm" onclick={openWebSettings}>{m.popup_account()}</Button>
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

  .topbar-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: none;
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
    border: 1px solid var(--line);
    border-radius: 9px;
    background: linear-gradient(145deg, var(--panel-2), var(--panel));
    box-shadow: inset 0 1px 0 color-mix(in srgb, var(--fg) 12%, transparent);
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

  .action-row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 7px;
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
</style>
