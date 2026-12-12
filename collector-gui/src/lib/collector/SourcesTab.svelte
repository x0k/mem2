<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Button, createQuery, Field, Panel, Spinner, Switch, type UiIcon } from "mem2-ui";
  import { untrack } from "svelte";
  import ChevronDown from "~icons/lucide/chevron-down";
  import Folder from "~icons/lucide/folder";
  import Inbox from "~icons/lucide/inbox";
  import Mail from "~icons/lucide/mail";
  import Pause from "~icons/lucide/pause";
  import Play from "~icons/lucide/play";
  import Plus from "~icons/lucide/plus";
  import Rss from "~icons/lucide/rss";
  import Save from "~icons/lucide/save";
  import Youtube from "~icons/lucide/youtube";

  import { getApp } from "../store.svelte";
  import {
    sourcePreviews,
    type RuleConfig,
    type SourceConfig,
    type SourcePreview,
    type Stats,
  } from "../tauri";
  import AddSourceTab from "./AddSourceTab.svelte";
  import { INTERVAL_PRESETS, isPresetInterval } from "./interval";

  const app = getApp();

  function plainStats(stats: Stats): string {
    const parts: string[] = [];
    if (stats.created > 0) parts.push(`Added ${stats.created}`);
    if (stats.updated > 0) parts.push(`Updated ${stats.updated}`);
    if (stats.duplicate > 0) parts.push(`Already had ${stats.duplicate}`);
    if (stats.failed > 0) parts.push(`Failed ${stats.failed}`);
    return parts.length > 0 ? parts.join(" · ") : "Nothing new";
  }

  const TYPE_LABELS: Record<string, string> = {
    folder: "Folder",
    maildir: "Mail folder",
    rss: "News feed",
    imap: "Email inbox",
    youtube_takeout: "YouTube history file",
    youtube_api: "YouTube channel",
  };
  const TYPE_ICONS: Record<string, UiIcon> = {
    folder: Folder,
    maildir: Mail,
    rss: Rss,
    imap: Inbox,
    youtube_takeout: Youtube,
    youtube_api: Youtube,
  };
  const RULE_SOURCE_TYPES = ["", "note", "web", "video", "document", "other"];

  function typeLabel(src: SourceConfig): string {
    return TYPE_LABELS[src.type] ?? src.type;
  }

  function pathLabel(src: SourceConfig): string {
    switch (src.type) {
      case "rss":
        return "Feed file";
      case "maildir":
        return "Mail folder";
      case "youtube_takeout":
        return "Takeout file or folder";
      default:
        return "Folder to watch";
    }
  }

  // Explicit per-source custom-mode state (see SettingsDialog): deriving
  // "custom" from the value alone strands the select on "Custom…" with
  // no input when the current value happens to be a preset.
  let customInterval = $state<Record<number, boolean>>({});

  function setIntervalPreset(src: SourceConfig, index: number, raw: string): void {
    if (raw === "custom") {
      // Mode only: materializing a value here would dirty the form (and
      // pin the source to 300 instead of inheriting the global interval)
      // before the user types anything.
      customInterval[index] = true;
    } else {
      customInterval[index] = false;
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) src.interval_secs = parsed;
    }
  }

  // The add-source wizard lives inline in this tab. Deep links for adding
  // a source open it on mount; in-page "Add a source" buttons just flip
  // this local state.
  let wizardOpen = $state(
    page.url.searchParams.get("tab") === "add" || page.url.searchParams.get("add") === "1",
  );
  let expanded = $state<Record<number, boolean>>({});
  let advancedOpen = $state<Record<number, boolean>>({});
  // Subtitles for YouTube channel sources need a fetch_subtitles command
  // (yt-dlp); the channel source itself works without it via the Data API.
  const fetchSubtitlesConfigured = $derived.by(() => {
    const command = app.config?.tools?.commands?.["fetch_subtitles"];
    return typeof command === "string" && command.trim().length > 0;
  });
  let pendingRemoveIndex = $state<number | null>(null);
  let expandedInitialized = false;

  // Per-source preview data (item counts + samples from the collector
  // state file). Refetches when the connection becomes ready and after
  // a collection run finishes (app.outcomes identity changes then).
  const previewsQuery = createQuery({
    initialValue: [] as SourcePreview[],
    execute: async (_signal, ready: boolean, _outcomes: unknown) =>
      ready ? await sourcePreviews() : [],
    deps: (): [boolean, unknown] => [app.connectionReady, app.outcomes],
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

  // Seed the card state once the config arrives (first source open).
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
      result[i] = i === 0;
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
    customInterval = reindexRecord(customInterval, index);
    pendingRemoveIndex = null;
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

  function hasBrowse(src: SourceConfig): boolean {
    return (
      src.type === "folder" ||
      src.type === "maildir" ||
      src.type === "rss" ||
      src.type === "youtube_takeout"
    );
  }

  function showsPath(src: SourceConfig): boolean {
    return src.type !== "imap" && src.type !== "youtube_api";
  }

  function sourceSubtitle(src: SourceConfig): string {
    if (typeof src?.url === "string" && src.url) return src.url;
    if (typeof src?.path === "string" && src.path) return src.path;
    if (src.type === "imap" && typeof src.host === "string" && src.host) return src.host;
    if (src.type === "youtube_api" && typeof src.channel_id === "string" && src.channel_id)
      return src.channel_id;
    return "";
  }

  // The collector names previews by configured source name, falling back
  // to `<type>-<n>` (1-based position) for unnamed sources — the same
  // fallback the card header name uses.
  function sourcePreviewName(src: SourceConfig, si: number): string {
    return src.name || `${src.type ?? "folder"}-${si + 1}`;
  }

  function previewFor(src: SourceConfig, si: number): SourcePreview | undefined {
    return previewsByName.get(sourcePreviewName(src, si));
  }

  function relativeTime(secs: number): string {
    const diffSecs = Math.max(0, Math.floor(Date.now() / 1000) - secs);
    if (diffSecs < 60) return "just now";
    const minutes = Math.floor(diffSecs / 60);
    if (minutes < 60) return `${minutes}m ago`;
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return `${hours}h ago`;
    const days = Math.floor(hours / 24);
    if (days < 30) return `${days}d ago`;
    return new Date(secs * 1000).toLocaleDateString();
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
    if (diffMs <= 0) return "next check due now";
    const totalMins = Math.ceil(diffMs / 60000);
    if (totalMins < 60) return `next check in ${totalMins}m`;
    if (totalMins < 1440) {
      const hours = Math.floor(totalMins / 60);
      const mins = totalMins % 60;
      return mins > 0 ? `next check in ${hours}h ${mins}m` : `next check in ${hours}h`;
    }
    return `next check in ${Math.floor(totalMins / 1440)}d`;
  }

  function sourceHeaderSubtitle(src: SourceConfig, si: number): string {
    const location = sourceSubtitle(src);
    const label = typeLabel(src);
    const parts = [location ? `${label} · ${location}` : label];
    const preview = previewFor(src, si);
    if (preview) {
      if (preview.items > 0) {
        parts.push(`${preview.items} ${preview.items === 1 ? "item" : "items"} collected`);
      }
      if (preview.latestMtimeSecs > 0) {
        parts.push(`newest item ${relativeTime(preview.latestMtimeSecs)}`);
      }
    }
    const outcome = outcomeFor(src, si);
    if (outcome) {
      parts.push(`last run: ${plainStats(outcome.stats)}`);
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

  function toggleAdvanced(index: number): void {
    advancedOpen[index] = !advancedOpen[index];
  }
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
  <div class="min-h-0 flex-1 space-y-4 overflow-y-auto">
    {#if !wizardOpen}
      <div class="flex flex-wrap items-center gap-3">
        <Button disabled={app.busy !== null} onclick={() => (wizardOpen = true)}
          ><Plus class="size-4 shrink-0" aria-hidden="true" />Add a source</Button
        >
        <span class="text-muted text-sm">
          {app.config.sources.length}
          {app.config.sources.length === 1 ? "source" : "sources"}
        </span>
        <span class="flex-1"></span>
        {#if app.dirty}
          <span class="text-warn text-sm font-medium">Unsaved changes</span>
        {/if}
        {#if app.busy}
          <span class="text-muted flex items-center gap-1.5 text-sm">
            <Spinner />
            {app.busy}…
          </span>
        {/if}
        <Button
          variant="primary"
          disabled={!app.dirty || app.busy !== null}
          onclick={() => void app.doSaveSettings()}
          ><Save class="size-4 shrink-0" aria-hidden="true" />Save changes</Button
        >
      </div>
    {/if}

    {#if wizardOpen}
      <AddSourceTab onDone={() => (wizardOpen = false)} onCancel={() => (wizardOpen = false)} />
    {:else if app.config.sources.length === 0}
      <Panel title="Empty collection">
        <p class="text-muted text-sm">
          Nothing is being collected yet. Add a source and the collector will keep it up to date on
          its own.
        </p>
        <div class="mt-3 flex flex-wrap gap-2">
          <Button variant="primary" onclick={() => (wizardOpen = true)}>Add a source</Button>
          <Button onclick={() => void goto(resolve("/capture?mode=file"))}
            >Capture a file instead</Button
          >
        </div>
      </Panel>
    {/if}

    {#if !wizardOpen && app.config.sources.length > 0}
      <Panel title="Collecting">
        <div class="flex flex-wrap items-center gap-x-4 gap-y-3">
          <span
            class={["size-2.5 shrink-0 rounded-full", app.daemonRunning ? "bg-accent" : "bg-warn"]}
            aria-hidden="true"
          ></span>
          <p class="min-w-52 flex-1 text-sm">
            <span class="text-ink font-medium"
              >{app.daemonRunning ? "Collecting now" : "Paused"}</span
            ><span class="text-muted"
              >{app.daemonRunning
                ? " — mem2 checks your sources automatically and adds anything new."
                : " — new items won't be added until you turn collecting on."}</span
            >
          </p>
          <div class="ml-auto flex flex-wrap items-center gap-2">
            <Button disabled={app.busy !== null} onclick={() => void app.doRunOnce(false)}
              >Collect now</Button
            >
            <Button
              disabled={app.busy !== null}
              title="See what would be added — saves nothing"
              onclick={() => void app.doRunOnce(true)}>Preview</Button
            >
            {#if app.daemonRunning}
              <Button
                variant="danger-ghost"
                disabled={app.busy !== null}
                onclick={() => void app.doStop()}
                ><Pause class="size-4 shrink-0" aria-hidden="true" />Pause collecting</Button
              >
            {:else}
              <Button
                variant="primary"
                disabled={app.busy !== null}
                onclick={() => void app.doStart()}
                ><Play class="size-4 shrink-0" aria-hidden="true" />Turn on automatic collecting</Button
              >
            {/if}
            {#if app.busy}
              <span class="text-muted flex items-center gap-1.5 text-sm">
                <Spinner />
                {app.busy}…
              </span>
            {/if}
          </div>
        </div>
        <label
          class="text-muted mt-3 flex items-center gap-1.5 text-sm"
          title="Opens mem2-collect in the background when you sign in to this computer."
        >
          <input
            type="checkbox"
            class="accent-accent"
            checked={app.autostart}
            disabled={app.busy !== null}
            onchange={(event) => void app.toggleAutostart(event.currentTarget.checked)}
          />
          Start collecting when I log in
        </label>
      </Panel>
    {/if}

    {#if !wizardOpen}
      {#each app.config.sources as src, si (si)}
        {const KindIcon = $derived(TYPE_ICONS[src.type] ?? Folder)}
        {const preview = $derived(previewFor(src, si))}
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
                >{src.name || typeLabel(src)}</span
              >
              <span class="text-muted block truncate text-sm" title={sourceHeaderSubtitle(src, si)}
                >{sourceHeaderSubtitle(src, si)}</span
              >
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
            <div class="border-line mt-4 space-y-3 border-t pt-4">
              {#if preview && preview.items === 0}
                <p class="text-muted text-sm">Nothing collected from here yet.</p>
              {/if}

              {#if src.__passwordLiteralSet}
                <Alert variant="warning">
                  This source stores a mailbox password directly in the config file. Safer to move
                  it into an environment variable (see Password setting below) and remove the
                  password from the raw config.
                </Alert>
              {/if}

              <Field
                label="Name"
                hint="A label you'll recognise in activity. Example: My notes vault."
              >
                <input bind:value={src.name} placeholder="inbox" />
              </Field>

              {#if showsPath(src)}
                <div>
                  <span id="path-label-{si}" class="text-muted text-[13px]">{pathLabel(src)}</span>
                  <div class="mt-1.5 flex items-stretch gap-2">
                    <input
                      class="field min-w-0 flex-1"
                      aria-labelledby="path-label-{si}"
                      bind:value={src.path}
                      placeholder="~/Documents"
                    />
                    {#if hasBrowse(src)}
                      <Button
                        class="shrink-0 self-stretch"
                        disabled={app.busy !== null}
                        onclick={() => void app.browseSource(src)}
                      >
                        Browse…
                      </Button>
                    {/if}
                  </div>
                  <p class="text-muted mt-1.5 text-xs leading-5">
                    The place mem2 watches for new items. Use Browse to pick it.
                  </p>
                </div>
              {/if}

              <div class="grid gap-3 sm:grid-cols-2">
                <Field label="Check automatically">
                  <div class="flex items-center gap-2">
                    <select
                      class="field w-auto shrink-0"
                      aria-label="Check automatically"
                      value={customInterval[si] || !isPresetInterval(src.interval_secs)
                        ? "custom"
                        : String(src.interval_secs)}
                      onchange={(event) => setIntervalPreset(src, si, event.currentTarget.value)}
                    >
                      {#each INTERVAL_PRESETS as preset (preset.value)}
                        <option value={String(preset.value)}>{preset.label}</option>
                      {/each}
                      <option value="custom">Custom…</option>
                    </select>
                    {#if customInterval[si] || !isPresetInterval(src.interval_secs)}
                      <input
                        type="number"
                        min="1"
                        class="field w-24"
                        aria-label="Custom interval in seconds"
                        bind:value={src.interval_secs}
                      />
                      <span class="text-muted text-sm">seconds</span>
                    {/if}
                  </div>
                </Field>
              </div>

              {#if src.type === "folder" && (!src.rules || src.rules.length === 0)}
                <Alert variant="warning">
                  mem2 won't collect anything from this folder until at least one matching rule is
                  set below. The Add source tab presets one for folders and vaults.
                </Alert>
              {/if}

              {#if src.type === "rss"}
                <Field
                  label="Feed URL"
                  hint="The feed's web address. Leave empty if using the feed file below."
                >
                  <input bind:value={src.url} placeholder="https://example.com/feed.xml" />
                </Field>
              {/if}

              {#if src.type === "imap"}
                <div class="grid gap-3 sm:grid-cols-2">
                  <Field label="Mail server" hint="Example: imap.example.com">
                    <input bind:value={src.host} placeholder="imap.example.com" />
                  </Field>
                  <Field label="Port" hint="Usually 993 for secure connections, 143 otherwise.">
                    <input type="number" min="1" max="65535" bind:value={src.port} />
                  </Field>
                </div>
                <Switch
                  title="Use a secure connection"
                  description="Encrypt the connection (most servers)."
                  checked={src.tls === true}
                  onchange={(value) => (src.tls = value)}
                />
                <div class="grid gap-3 sm:grid-cols-2">
                  <Field label="Email address or username">
                    <input bind:value={src.username} autocomplete="username" />
                  </Field>
                  <Field
                    label="Password setting"
                    hint="Type the NAME of the setting that holds your mailbox password — not the password itself. Example: MEM2_IMAP_PASSWORD"
                  >
                    <input bind:value={src.password_env} placeholder="MEM2_IMAP_PASSWORD" />
                  </Field>
                  <Field label="Mailbox name" hint="Usually INBOX">
                    <input bind:value={src.mailbox} placeholder="INBOX" />
                  </Field>
                  <Field
                    label="New messages per check"
                    hint="Maximum to import in one check, so a big backlog doesn't flood mem2 at once."
                  >
                    <input type="number" min="1" bind:value={src.max_per_poll} />
                  </Field>
                </div>
              {/if}

              {#if src.type === "youtube_api"}
                <div class="grid gap-3 sm:grid-cols-2">
                  <Field
                    label="Channel ID"
                    hint="Starts with UC… — copied from the channel's About page."
                  >
                    <input bind:value={src.channel_id} placeholder="UC…" />
                  </Field>
                  <Field
                    label="YouTube API key setting"
                    hint="Name of the setting holding your YouTube API key — not the key itself. Example: YOUTUBE_API_KEY"
                  >
                    <input bind:value={src.api_key_env} placeholder="YOUTUBE_API_KEY" />
                  </Field>
                </div>
              {/if}

              <button
                type="button"
                class="border-line bg-canvas flex w-full cursor-pointer items-center gap-2 rounded-md border px-3 py-2 text-left"
                aria-expanded={advancedOpen[si] ?? false}
                onclick={() => toggleAdvanced(si)}
              >
                <span class="text-muted w-4 shrink-0 text-center text-xs" aria-hidden="true"
                  >{advancedOpen[si] ? "▼" : "▶"}</span
                >
                <span class="font-semibold">More options</span>
                <span class="text-muted text-xs"
                  >Matching rules and special cases. Most people never need these.</span
                >
              </button>

              {#if advancedOpen[si]}
                <div class="space-y-3">
                  {#if src.type === "folder"}
                    <Switch
                      title="Look inside subfolders"
                      description="Also collect files in folders inside this folder."
                      checked={src.recursive !== false}
                      onchange={(value) => (src.recursive = value)}
                    />
                  {/if}

                  {#if src.type === "rss"}
                    <div class="grid gap-3 sm:grid-cols-2">
                      <Switch
                        title="Get the full article page"
                        description="Fetch the full article page for each new item."
                        checked={src.fetch_article === true}
                        onchange={(value) => (src.fetch_article = value)}
                      />
                      <Switch
                        title="Turn speech into text"
                        description="When an episode has no transcript, download its audio and transcribe it."
                        checked={src.transcribe === true}
                        onchange={(value) => (src.transcribe = value)}
                      />
                    </div>
                  {/if}

                  {#if src.type === "youtube_takeout" || src.type === "youtube_api"}
                    <Switch
                      title="Get subtitles when available"
                      description="Also fetch published subtitles for each video."
                      checked={src.fetch_transcripts === true}
                      onchange={(value) => (src.fetch_transcripts = value)}
                    />
                  {/if}

                  {#if src.type === "youtube_api" && !fetchSubtitlesConfigured}
                    <div class="flex flex-wrap items-center gap-2">
                      <span class="text-muted text-xs"
                        >Subtitles need yt-dlp configured in Settings.</span
                      >
                      <Button
                        size="sm"
                        variant="ghost"
                        onclick={() => app.openSettingsToCommand("fetch_subtitles")}
                        >Add in Settings</Button
                      >
                    </div>
                  {/if}

                  <div>
                    <div class="flex items-center justify-between gap-2">
                      <h3 class="text-sm font-semibold">What to include</h3>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={app.busy !== null}
                        onclick={() => addRule(src)}>Add matching rule</Button
                      >
                    </div>
                    <p class="text-muted mt-1 text-xs">
                      Rules decide which items are saved. Most sources work with the preset rule —
                      leave these alone unless collecting the wrong things.
                    </p>
                    <div class="mt-2 space-y-3">
                      {#each src.rules as rule, ri (ri)}
                        <div class="card-sm space-y-3">
                          <div class="flex items-center justify-between gap-2">
                            <span class="text-muted text-xs font-medium">Match {ri + 1}</span>
                            <Button
                              size="sm"
                              variant="danger-ghost"
                              disabled={app.busy !== null}
                              onclick={() => removeRule(src, ri)}>Remove rule</Button
                            >
                          </div>
                          <div class="grid gap-3 sm:grid-cols-2">
                            <Field
                              label="Path pattern"
                              hint="Example: notes/** matches everything under a notes folder. Blank matches all."
                            >
                              <input bind:value={rule.path_glob} placeholder="notes/**" />
                            </Field>
                            <Field
                              label="File name pattern"
                              hint="Example: *.md for Markdown files. Blank matches all names."
                            >
                              <input bind:value={rule.filename_glob} placeholder="*.md" />
                            </Field>
                            <Field
                              label="File endings"
                              hint="Separate with commas. Example: md, pdf. Blank means all types."
                            >
                              <input
                                value={extText(rule)}
                                placeholder="md, pdf"
                                oninput={(event) => setExt(rule, event.currentTarget.value)}
                              />
                            </Field>
                            <Field label="Sender contains" hint="Mail only. Example: example.org">
                              <input bind:value={rule.from_contains} />
                            </Field>
                            <Field label="Subject contains">
                              <input bind:value={rule.subject_contains} />
                            </Field>
                            <Field
                              label="Text contains"
                              hint="Only save when the text includes these words."
                            >
                              <input bind:value={rule.content_contains} />
                            </Field>
                            <Field
                              label="Advanced text pattern"
                              hint="A pattern for matching text (regular expression). Example: invoice|receipt. Leave blank unless you know patterns."
                            >
                              <input class="font-mono text-xs" bind:value={rule.content_regex} />
                            </Field>
                            <Field label="Treat matches as">
                              <select
                                value={rule.source_type ?? ""}
                                onchange={(event) => {
                                  const value = event.currentTarget.value;
                                  rule.source_type = value === "" ? null : value;
                                }}
                              >
                                {#each RULE_SOURCE_TYPES as st (st || "(default)")}
                                  <option value={st}>{st || "Same as source"}</option>
                                {/each}
                              </select>
                            </Field>
                          </div>
                          <Switch
                            title="Skip matching documents"
                            description="Drop documents that match this rule instead of capturing them."
                            checked={rule.skip === true}
                            onchange={(value) => (rule.skip = value)}
                          />
                        </div>
                      {/each}
                    </div>
                  </div>

                  <div>
                    <div class="flex items-center justify-between gap-2">
                      <h3 class="text-sm font-semibold">Locked PDF passwords</h3>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={app.busy !== null}
                        onclick={() => addPdfPassword(src)}>Add PDF password</Button
                      >
                    </div>
                    <p class="text-muted mt-1 text-xs">
                      Passwords for PDFs that ask for one, matched by file pattern.
                    </p>
                    <div class="mt-2 space-y-2">
                      {#each Object.entries(src.pdf_passwords ?? {}) as [glob, password], pi (pi)}
                        <div class="grid items-end gap-2 sm:grid-cols-[1fr_1fr_auto]">
                          <Field label="File pattern" hint="Example: bank/*.pdf">
                            <input
                              value={glob}
                              placeholder="*.pdf"
                              onchange={(event) =>
                                renamePdfPassword(src, glob, event.currentTarget.value)}
                            />
                          </Field>
                          <Field
                            label="Password"
                            hint="Leave blank if this password is already saved in the file."
                          >
                            <input
                              type="password"
                              value={password}
                              placeholder="•••••• (leave blank to keep)"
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
                            onclick={() => removePdfPassword(src, glob)}>Remove</Button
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
                  <span class="text-sm">Really remove? Saving will delete it from the config.</span>
                  <Button
                    size="sm"
                    variant="danger-ghost"
                    disabled={app.busy !== null}
                    onclick={() => removeSource(si)}>Confirm removal</Button
                  >
                  <Button size="sm" variant="ghost" onclick={() => (pendingRemoveIndex = null)}
                    >Keep</Button
                  >
                </div>
              {:else}
                <div class="border-line flex justify-end border-t pt-3">
                  <Button
                    variant="danger-ghost"
                    disabled={app.busy !== null}
                    onclick={() => (pendingRemoveIndex = si)}>Remove source</Button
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
