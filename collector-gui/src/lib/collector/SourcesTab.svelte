<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Button, Field, Panel, Spinner, Switch } from "mem2-ui";
  import { localeManager } from "mem2-ui/locale.svelte.js";
  import { createQuery } from "mem2-ui/task.svelte.js";
  import { type UiIcon } from "mem2-ui/types.js";
  import { tick, untrack } from "svelte";
  import ChevronDown from "~icons/lucide/chevron-down";
  import Folder from "~icons/lucide/folder";
  import Inbox from "~icons/lucide/inbox";
  import Mail from "~icons/lucide/mail";
  import Pause from "~icons/lucide/pause";
  import Play from "~icons/lucide/play";
  import Plus from "~icons/lucide/plus";
  import Rss from "~icons/lucide/rss";
  import Save from "~icons/lucide/save";
  import X from "~icons/lucide/x";
  import Youtube from "~icons/lucide/youtube";

  import AddSourceTab from "#lib/collector/AddSourceTab.svelte";
  import BusyLabel from "#lib/collector/BusyLabel.svelte";
  import DisclosureButton from "#lib/collector/DisclosureButton.svelte";
  import IntervalSelect from "#lib/collector/IntervalSelect.svelte";
  import PathField from "#lib/collector/PathField.svelte";
  import {
    sourceHasLocalPath,
    sourceKindLabel,
    sourcePathLabel,
    sourcePreviewName,
    sourceSubtitle,
  } from "#lib/collector/sourceKind";
  import SourceTypeFields from "#lib/collector/SourceTypeFields.svelte";
  import { gotoCollectorToolCommand } from "#lib/collector/tab";
  import { sourceTypeLabel } from "#lib/documentCard";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp, plainStats } from "#lib/store.svelte";
  import {
    sourcePreviews,
    type RuleConfig,
    type SourceConfig,
    type SourcePreview,
  } from "#lib/tauri";

  const app = getApp();

  const TYPE_ICONS: Record<string, UiIcon> = {
    folder: Folder,
    maildir: Mail,
    rss: Rss,
    imap: Inbox,
    youtube_takeout: Youtube,
    youtube_api: Youtube,
  };
  const RULE_SOURCE_TYPES = ["", "note", "web", "video", "document", "other"];

  // The add-source wizard lives inline in this tab. Deep links for adding
  // a source open it on mount; in-page "Add a source" buttons just flip
  // this local state.
  let wizardOpen = $state(
    page.url.searchParams.get("tab") === "add" || page.url.searchParams.get("add") === "1",
  );
  // Adding a source edits the config, so in read-only-config
  // launches the wizard never shows, even when deep-linked: the
  // flag only arrives with the async app-info load, after this
  // state was initialized from the URL.
  const wizardShown = $derived(wizardOpen && !app.configReadOnly);
  let expanded = $state<Record<number, boolean>>({});
  let advancedOpen = $state<Record<number, boolean>>({});
  // Subtitles for YouTube channel sources need a fetch_subtitles command
  // (yt-dlp); the channel source itself works without it via the Data API.
  const fetchSubtitlesConfigured = $derived.by(() => {
    const command = app.config?.tools?.commands?.["fetch_subtitles"];
    return typeof command === "string" && command.trim().length > 0;
  });
  let pendingRemoveIndex = $state<number | null>(null);
  let confirmDiscard = $state(false);
  let expandedInitialized = false;

  // Per-source preview data (item counts + samples from the collector
  // state file). Refetches when the connection becomes ready, after a
  // collection run finishes (app.outcomes identity changes then), and
  // after a save reloads the config (app.config identity changes then).
  const previewsQuery = createQuery({
    initialValue: [] as SourcePreview[],
    execute: async (_signal, ready: boolean, _outcomes: unknown, _config: unknown) =>
      ready ? await sourcePreviews() : [],
    deps: (): [boolean, unknown, unknown] => [app.connectionReady, app.outcomes, app.config],
  });
  const previewsByName = $derived.by(
    () => new Map(previewsQuery.current.map((preview) => [preview.name, preview])),
  );

  // Ticking clock driving the "next check" countdowns in card subtitles;
  // refreshed every 30s, cleaned up on unmount.
  let nowMs = $state(Date.now());
  $effect(() => {
    const timer = setInterval(() => {
      nowMs = Date.now();
    }, 30_000);
    return () => clearInterval(timer);
  });

  // Seed the card state once the config arrives (all cards start closed).
  // Also honours a wizard finish request to open the freshly added source.
  $effect(() => {
    const expandIndex = app.expandSourceIndex;
    if (!expandedInitialized && app.config) {
      expandedInitialized = true;
      expanded = initExpanded(app.config.sources);
    }
    if (expandIndex !== null) {
      expanded[expandIndex] = true;
      untrack(() => {
        app.expandSourceIndex = null;
      });
    }
  });

  function initExpanded(sources: SourceConfig[]): Record<number, boolean> {
    const result: Record<number, boolean> = {};
    (Array.isArray(sources) ? sources : []).forEach((_, i) => {
      result[i] = false;
    });
    return result;
  }

  function extText(rule: RuleConfig): string {
    return Array.isArray(rule?.ext) ? rule.ext.join(", ") : "";
  }

  function setExt(rule: RuleConfig, value: string): void {
    rule.ext = value
      .split(",")
      .map((part) => part.trim())
      .filter((part) => part.length > 0);
  }

  // Shift per-index UI records after a removal so each source keeps its
  // own expanded/advanced/custom-interval state.
  function reindexRecord(
    record: Record<number, boolean>,
    removed: number,
  ): Record<number, boolean> {
    const next: Record<number, boolean> = {};
    for (const [key, value] of Object.entries(record)) {
      const i = Number(key);
      if (i < removed) next[i] = value;
      else if (i > removed) next[i - 1] = value;
    }
    return next;
  }

  function removeSource(index: number): void {
    if (!app.config?.sources) return;
    app.config.sources.splice(index, 1);
    expanded = reindexRecord(expanded, index);
    advancedOpen = reindexRecord(advancedOpen, index);
    pendingRemoveIndex = null;
  }

  function discardChangesClick(): void {
    if (!confirmDiscard) {
      confirmDiscard = true;
      return;
    }
    confirmDiscard = false;
    app.discardChanges();
  }

  function addRule(src: SourceConfig): void {
    src.rules ??= [];
    src.rules.push({ ext: [] });
  }

  function removeRule(src: SourceConfig, index: number): void {
    src.rules?.splice(index, 1);
  }

  function addPdfPassword(src: SourceConfig): void {
    src.pdf_passwords ??= {};
    let glob = "*.pdf";
    let suffix = 2;
    while (glob in src.pdf_passwords) {
      glob = `*.pdf${suffix}`;
      suffix += 1;
    }
    src.pdf_passwords[glob] = "";
  }

  function removePdfPassword(src: SourceConfig, glob: string): void {
    const rest = { ...(src.pdf_passwords ?? {}) };
    delete rest[glob];
    src.pdf_passwords = rest;
  }

  function renamePdfPassword(src: SourceConfig, oldGlob: string, newGlob: string): void {
    if (!newGlob || newGlob === oldGlob) return;
    src.pdf_passwords = Object.fromEntries(
      Object.entries(src.pdf_passwords ?? {}).map(([key, value]) => [
        key === oldGlob ? newGlob : key,
        value,
      ]),
    );
  }

  function previewFor(src: SourceConfig, si: number): SourcePreview | undefined {
    return previewsByName.get(sourcePreviewName(src, si));
  }

  function relativeTime(secs: number): string {
    const diffSecs = Math.max(0, Math.floor(Date.now() / 1000) - secs);
    if (diffSecs < 60) return m.sources_time_just_now();
    const minutes = Math.floor(diffSecs / 60);
    if (minutes < 60) return m.sources_time_minutes_ago({ count: minutes });
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return m.sources_time_hours_ago({ count: hours });
    const days = Math.floor(hours / 24);
    if (days < 30) return m.sources_time_days_ago({ count: days });
    return new Date(secs * 1000).toLocaleDateString(localeManager.locale);
  }

  // Last-run outcome for this source, matched by the same name the
  // collector uses for previews/outcomes.
  function outcomeFor(src: SourceConfig, si: number) {
    const name = sourcePreviewName(src, si);
    return app.outcomes.find((outcome) => outcome.source === name);
  }

  // "next check in 4m" / "next check due now" segment, or null when the
  // countdown doesn't apply: daemon paused, no collection recorded this
  // session, or no positive interval.
  function nextCheckLabel(src: SourceConfig, si: number): string | null {
    if (!app.daemonRunning) return null;
    const last = app.lastCollectionAt[sourcePreviewName(src, si)];
    if (typeof last !== "number") return null;
    const intervalSecs = src.interval_secs ?? app.config?.interval_secs ?? 300;
    if (!(intervalSecs > 0)) return null;
    const diffMs = last + intervalSecs * 1000 - nowMs;
    if (diffMs <= 0) return m.sources_next_check_due_now();
    const totalMins = Math.ceil(diffMs / 60000);
    if (totalMins < 60) return m.sources_next_check_in_minutes({ count: totalMins });
    if (totalMins < 1440) {
      const hours = Math.floor(totalMins / 60);
      const mins = totalMins % 60;
      return mins > 0
        ? m.sources_next_check_in_hours_minutes({ hours, minutes: mins })
        : m.sources_next_check_in_hours({ count: hours });
    }
    return m.sources_next_check_in_days({ count: Math.floor(totalMins / 1440) });
  }

  function sourceHeaderSubtitle(src: SourceConfig, si: number): string {
    const location = sourceSubtitle(src);
    const label = sourceKindLabel(src);
    const parts = [location ? `${label} · ${location}` : label];
    const preview = previewFor(src, si);
    if (preview) {
      if (preview.items > 0) {
        parts.push(m.sources_items_collected({ count: preview.items }));
      }
      if (preview.latestMtimeSecs > 0) {
        parts.push(m.sources_newest_item({ time: relativeTime(preview.latestMtimeSecs) }));
      }
    }
    const outcome = outcomeFor(src, si);
    if (outcome) {
      parts.push(m.sources_last_run({ stats: plainStats(outcome.stats) }));
    }
    const nextCheck = nextCheckLabel(src, si);
    if (nextCheck) {
      parts.push(nextCheck);
    }
    return parts.join(" · ");
  }

  function toggleSource(index: number): void {
    expanded[index] = !expanded[index];
  }
</script>

{#if !app.config}
  <Panel>
    {#if app.loadFailed}
      <p class="text-err text-sm">{m.sources_load_failed()}</p>
      <Button class="mt-2" onclick={() => app.retryLoad()}>{m.sources_retry()}</Button>
    {:else}
      <p class="text-muted flex items-center gap-2 text-sm">
        <Spinner />
        {m.sources_loading_config()}
      </p>
    {/if}
  </Panel>
{:else}
  <div class="min-h-0 flex-1 space-y-4 overflow-y-auto">
    {#if !wizardShown}
      <div class="flex flex-wrap items-center gap-3">
        <Button
          disabled={app.busy !== null || app.configReadOnly}
          onclick={() => (wizardOpen = true)}
          ><Plus class="size-4 shrink-0" aria-hidden="true" />{m.sources_add_source()}</Button
        >
        <span class="text-muted text-sm"
          >{m.sources_source_count({ count: app.config.sources.length })}</span
        >
        <span class="flex-1"></span>
        {#if app.dirty}
          <span class="text-warn text-sm font-medium">{m.sources_unsaved_changes()}</span>
          <Button variant="ghost" disabled={app.busy !== null} onclick={discardChangesClick}
            >{confirmDiscard ? m.sources_confirm_discard() : m.sources_discard_changes()}</Button
          >
        {/if}
        <BusyLabel />
        <Button
          variant="primary"
          disabled={!app.dirty || app.busy !== null || app.configReadOnly}
          onclick={() => {
            confirmDiscard = false;
            void app.doSaveSettings();
          }}><Save class="size-4 shrink-0" aria-hidden="true" />{m.sources_save_changes()}</Button
        >
      </div>
    {/if}

    {#if wizardShown}
      <AddSourceTab onDone={() => (wizardOpen = false)} onCancel={() => (wizardOpen = false)} />
    {:else if app.config.sources.length === 0}
      <Panel title={m.sources_empty_title()}>
        <p class="text-muted text-sm">
          {m.sources_empty_body()}
        </p>
        <div class="mt-3 flex flex-wrap gap-2">
          <Button
            variant="primary"
            disabled={app.configReadOnly}
            onclick={() => (wizardOpen = true)}>{m.sources_add_source()}</Button
          >
          <Button onclick={() => void goto(resolve("/capture?mode=file"))}
            >{m.sources_capture_file_instead()}</Button
          >
        </div>
      </Panel>
    {/if}

    {#if !wizardShown && app.config.sources.length > 0}
      <Panel title={m.sources_collecting_title()}>
        <div class="flex flex-wrap items-center gap-x-4 gap-y-3">
          <span
            class={["size-2.5 shrink-0 rounded-full", app.daemonRunning ? "bg-accent" : "bg-warn"]}
            aria-hidden="true"
          ></span>
          <p class="min-w-52 flex-1 text-sm">
            <span class="text-ink font-medium"
              >{app.daemonRunning ? m.sources_collecting_now() : m.sources_paused()}</span
            ><span class="text-muted"
              >{app.daemonRunning
                ? ` — ${m.sources_collecting_description()}`
                : ` — ${m.sources_paused_description()}`}</span
            >
          </p>
          <div class="ml-auto flex flex-wrap items-center gap-2">
            <Button
              disabled={app.busy !== null || app.dirty}
              title={app.dirty ? m.sources_save_or_discard_first() : undefined}
              onclick={() => void app.doRunOnce(false)}>{m.sources_collect_now()}</Button
            >
            <Button
              disabled={app.busy !== null || app.dirty}
              title={app.dirty ? m.sources_save_or_discard_first() : undefined}
              onclick={() => void app.doRunOnce(true)}>{m.sources_preview()}</Button
            >
            {#if app.runProcessing}
              <Button variant="secondary" onclick={() => app.doCancelRun()}
                ><X class="size-4 shrink-0" aria-hidden="true" />{m.sources_cancel_run()}</Button
              >
            {/if}
            {#if app.daemonRunning}
              <Button
                variant="danger-ghost"
                disabled={app.busy !== null}
                onclick={() => void app.doStop()}
                ><Pause
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.sources_pause_collecting()}</Button
              >
            {:else}
              <Button
                variant="primary"
                disabled={app.busy !== null || app.dirty}
                title={app.dirty ? m.sources_save_or_discard_first() : undefined}
                onclick={() => void app.doStart()}
                ><Play
                  class="size-4 shrink-0"
                  aria-hidden="true"
                />{m.sources_turn_on_collecting()}</Button
              >
            {/if}
            <BusyLabel />
          </div>
        </div>
        <p class="text-muted mt-2 text-xs">
          {app.dirty ? m.sources_dirty_collecting_note() : m.sources_preview_note()}
        </p>
        <Switch
          compact
          class="mt-3"
          title={m.sources_autostart_title()}
          description={m.sources_autostart_description()}
          checked={app.autostart}
          onchange={(value) => void app.toggleAutostart(value)}
        />
      </Panel>
    {/if}

    {#if !wizardShown}
      {#each app.config.sources as src, si (si)}
        {const KindIcon = $derived(TYPE_ICONS[src.type] ?? Folder)}
        {const preview = $derived(previewFor(src, si))}
        {const shownError = $derived(
          preview?.error && (preview.path ?? null) === (src.path ?? null) ? preview.error : null,
        )}
        <div class="border-line bg-panel rounded-lg border p-4">
          <button
            type="button"
            class="focus-visible:outline-accent hover:bg-panel-2/60 flex w-full cursor-pointer items-center gap-3 rounded-md px-2 py-2 text-left transition-colors focus-visible:outline-2 focus-visible:outline-offset-[-2px]"
            aria-expanded={expanded[si] ?? false}
            onclick={() => toggleSource(si)}
          >
            <span
              class="border-line bg-canvas grid size-9 shrink-0 place-items-center rounded-md border"
              aria-hidden="true"
            >
              <KindIcon class="text-muted size-4" aria-hidden="true" />
            </span>
            <span class="min-w-0 flex-1">
              <span class="block truncate text-[15px] leading-snug font-semibold"
                >{src.name || sourceKindLabel(src)}</span
              >
              {#if shownError}
                <span class="text-err block truncate text-sm font-medium" title={shownError}
                  >{shownError}</span
                >
              {:else}
                <span
                  class="text-muted block truncate text-sm"
                  title={sourceHeaderSubtitle(src, si)}>{sourceHeaderSubtitle(src, si)}</span
                >
              {/if}
            </span>
            <ChevronDown
              class={[
                "text-muted ml-auto size-4 shrink-0 transition-transform",
                expanded[si] && "rotate-180",
              ]}
              aria-hidden="true"
            />
          </button>

          {#if expanded[si]}
            <!-- inert in read-only mode: every editor control inside
                 (fields, switches, remove) becomes unfocusable -->
            <div class="border-line mt-4 space-y-3 border-t pt-4" inert={app.configReadOnly}>
              {#if shownError}
                <Alert variant="error">
                  {m.sources_source_error({ error: shownError })}
                </Alert>
              {/if}

              {#if preview && preview.items === 0}
                <p class="text-muted text-sm">{m.sources_nothing_collected()}</p>
              {/if}

              {#if src.__passwordLiteralSet}
                <Alert variant="warning">
                  {m.sources_password_literal_warning()}
                </Alert>
              {/if}

              <Field label={m.sources_name_label()} hint={m.sources_name_hint()}>
                <input bind:value={src.name} placeholder="inbox" />
              </Field>

              {#if sourceHasLocalPath(src)}
                <PathField
                  id="path-{si}"
                  label={sourcePathLabel(src)}
                  bind:value={src.path}
                  hint={m.sources_path_hint()}
                  browse={sourceHasLocalPath(src) ? () => void app.browseSource(src) : undefined}
                />
              {/if}

              <div class="grid gap-3 sm:grid-cols-2">
                <Field label={m.sources_check_automatically()}>
                  <IntervalSelect
                    label={m.sources_check_automatically()}
                    bind:value={src.interval_secs}
                  />
                </Field>
              </div>

              {#if src.type === "folder" && (!src.rules || src.rules.length === 0)}
                <Alert variant="warning">
                  {m.sources_folder_no_rules_warning()}
                </Alert>
              {/if}

              {#if src.type === "rss"}
                <Field label={m.sources_feed_url()} hint={m.sources_feed_url_hint()}>
                  <input bind:value={src.url} placeholder="https://example.com/feed.xml" />
                </Field>
              {/if}

              <SourceTypeFields source={src} editor />

              <DisclosureButton
                bind:expanded={
                  () => advancedOpen[si] ?? false, (value) => (advancedOpen[si] = value)
                }
                label={m.sources_more_options()}
                detail={m.sources_more_options_detail()}
              />

              {#if advancedOpen[si]}
                <div class="space-y-3">
                  {#if src.type === "folder"}
                    <Switch
                      title={m.sources_recursive_title()}
                      description={m.sources_recursive_description()}
                      checked={src.recursive !== false}
                      onchange={(value) => (src.recursive = value)}
                    />
                  {/if}

                  {#if src.type === "rss"}
                    <div class="grid gap-3 sm:grid-cols-2">
                      <Switch
                        title={m.sources_fetch_article_title()}
                        description={m.sources_fetch_article_description()}
                        checked={src.fetch_article === true}
                        onchange={(value) => (src.fetch_article = value)}
                      />
                      <Switch
                        title={m.sources_transcribe_title()}
                        description={m.sources_transcribe_description()}
                        checked={src.transcribe === true}
                        onchange={(value) => (src.transcribe = value)}
                      />
                    </div>
                  {/if}

                  {#if src.type === "youtube_takeout" || src.type === "youtube_api"}
                    <Switch
                      title={m.sources_fetch_subtitles_title()}
                      description={m.sources_fetch_subtitles_description()}
                      checked={src.fetch_transcripts === true}
                      onchange={(value) => (src.fetch_transcripts = value)}
                    />
                  {/if}

                  {#if src.type === "youtube_api" && !fetchSubtitlesConfigured}
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="text-muted text-xs">{m.sources_subtitles_need_ytdlp()}</span>
                      <Button
                        size="sm"
                        variant="ghost"
                        onclick={() => gotoCollectorToolCommand("fetch_subtitles")}
                        >{m.sources_add_in_settings()}</Button
                      >
                    </div>
                  {/if}

                  <div>
                    <div class="flex items-center justify-between gap-2">
                      <h3 class="text-sm font-semibold">{m.sources_what_to_include()}</h3>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={app.busy !== null}
                        onclick={() => addRule(src)}>{m.sources_add_matching_rule()}</Button
                      >
                    </div>
                    <p class="text-muted mt-1 text-xs">
                      {m.sources_rules_hint()}
                    </p>
                    <div class="mt-2 space-y-3">
                      {#each src.rules as rule, ri (ri)}
                        <div class="card-sm space-y-3">
                          <div class="flex items-center justify-between gap-2">
                            <span class="text-muted text-xs font-medium"
                              >{m.sources_rule_match_number({ number: ri + 1 })}</span
                            >
                            <Button
                              size="sm"
                              variant="danger-ghost"
                              disabled={app.busy !== null}
                              onclick={() => removeRule(src, ri)}>{m.sources_remove_rule()}</Button
                            >
                          </div>
                          <div class="grid gap-3 sm:grid-cols-2">
                            <Field
                              label={m.sources_rule_path_pattern()}
                              hint={m.sources_rule_path_pattern_hint()}
                            >
                              <input bind:value={rule.path_glob} placeholder="notes/**" />
                            </Field>
                            <Field
                              label={m.sources_rule_filename_pattern()}
                              hint={m.sources_rule_filename_hint()}
                            >
                              <input bind:value={rule.filename_glob} placeholder="*.md" />
                            </Field>
                            <Field
                              label={m.sources_rule_file_endings()}
                              hint={m.sources_rule_file_endings_hint()}
                            >
                              <input
                                value={extText(rule)}
                                placeholder="md, pdf"
                                oninput={(event) => setExt(rule, event.currentTarget.value)}
                              />
                            </Field>
                            <Field
                              label={m.sources_rule_sender_contains()}
                              hint={m.sources_rule_sender_hint()}
                            >
                              <input bind:value={rule.from_contains} />
                            </Field>
                            <Field label={m.sources_rule_subject_contains()}>
                              <input bind:value={rule.subject_contains} />
                            </Field>
                            <Field
                              label={m.sources_rule_text_contains()}
                              hint={m.sources_rule_text_hint()}
                            >
                              <input bind:value={rule.content_contains} />
                            </Field>
                            <Field
                              label={m.sources_rule_advanced_pattern()}
                              hint={m.sources_rule_advanced_hint()}
                            >
                              <input class="font-mono text-xs" bind:value={rule.content_regex} />
                            </Field>
                            <Field label={m.sources_rule_treat_as()}>
                              <select
                                value={rule.source_type ?? ""}
                                onchange={(event) => {
                                  const value = event.currentTarget.value;
                                  rule.source_type = value === "" ? null : value;
                                }}
                              >
                                {#each RULE_SOURCE_TYPES as st (st || "(default)")}
                                  <option value={st}
                                    >{st
                                      ? sourceTypeLabel(st)
                                      : m.sources_rule_same_as_source()}</option
                                  >
                                {/each}
                              </select>
                            </Field>
                          </div>
                          <Switch
                            title={m.sources_rule_skip_title()}
                            description={m.sources_rule_skip_description()}
                            checked={rule.skip === true}
                            onchange={(value) => (rule.skip = value)}
                          />
                        </div>
                      {/each}
                    </div>
                  </div>

                  <div>
                    <div class="flex items-center justify-between gap-2">
                      <h3 class="text-sm font-semibold">{m.sources_pdf_passwords_title()}</h3>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={app.busy !== null}
                        onclick={() => addPdfPassword(src)}>{m.sources_add_pdf_password()}</Button
                      >
                    </div>
                    <p class="text-muted mt-1 text-xs">
                      {m.sources_pdf_passwords_hint()}
                    </p>
                    <div class="mt-2 space-y-2">
                      {#each Object.entries(src.pdf_passwords ?? {}) as [glob, password], pi (pi)}
                        <div class="grid items-end gap-2 sm:grid-cols-[1fr_1fr_auto]">
                          <Field
                            label={m.sources_pdf_file_pattern()}
                            hint={m.sources_pdf_file_pattern_hint()}
                          >
                            <input
                              value={glob}
                              placeholder="*.pdf"
                              onchange={(event) =>
                                renamePdfPassword(src, glob, event.currentTarget.value)}
                            />
                          </Field>
                          <Field
                            label={m.sources_pdf_password_label()}
                            hint={m.sources_pdf_password_hint()}
                          >
                            <input
                              type="password"
                              value={password}
                              placeholder={m.sources_pdf_password_placeholder()}
                              autocomplete="off"
                              oninput={(event) => {
                                src.pdf_passwords[glob] = event.currentTarget.value;
                              }}
                            />
                          </Field>
                          <Button
                            size="sm"
                            variant="danger-ghost"
                            disabled={app.busy !== null}
                            onclick={() => removePdfPassword(src, glob)}
                            >{m.sources_remove()}</Button
                          >
                        </div>
                      {/each}
                    </div>
                  </div>
                </div>
              {/if}

              {#if pendingRemoveIndex === si}
                <div
                  class="border-line flex flex-wrap items-center justify-end gap-2 border-t pt-3"
                >
                  <span class="text-sm">{m.sources_remove_confirm_question()}</span>
                  <Button
                    size="sm"
                    variant="danger-ghost"
                    data-remove-confirm={si}
                    disabled={app.busy !== null}
                    onclick={() => removeSource(si)}>{m.sources_confirm_removal()}</Button
                  >
                  <Button size="sm" variant="ghost" onclick={() => (pendingRemoveIndex = null)}
                    >{m.sources_keep()}</Button
                  >
                </div>
              {:else}
                <div class="border-line flex justify-end border-t pt-3">
                  <Button
                    variant="danger-ghost"
                    disabled={app.busy !== null}
                    onclick={() => {
                      pendingRemoveIndex = si;
                      void tick().then(() =>
                        document
                          .querySelector<HTMLElement>(`[data-remove-confirm="${si}"]`)
                          ?.focus(),
                      );
                    }}>{m.sources_remove_source()}</Button
                  >
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {/each}
    {/if}
  </div>
{/if}
