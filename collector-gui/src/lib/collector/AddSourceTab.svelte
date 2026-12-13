<script lang="ts">
  import { page } from "$app/state";
  import { Button, Field, IconButton, Panel, Spinner, Switch } from "mem2-ui";
  import { type UiIcon } from "mem2-ui/types.js";
  import { tick } from "svelte";
  import Check from "~icons/lucide/check";
  import FileAudio from "~icons/lucide/file-audio";
  import FileImage from "~icons/lucide/file-image";
  import FileText from "~icons/lucide/file-text";
  import Folder from "~icons/lucide/folder";
  import Inbox from "~icons/lucide/inbox";
  import Mail from "~icons/lucide/mail";
  import NotebookPen from "~icons/lucide/notebook-pen";
  import Play from "~icons/lucide/play";
  import Rss from "~icons/lucide/rss";
  import Video from "~icons/lucide/video";
  import X from "~icons/lucide/x";
  import Youtube from "~icons/lucide/youtube";

  import BusyLabel from "#lib/collector/BusyLabel.svelte";
  import CheckResultsList from "#lib/collector/CheckResultsList.svelte";
  import DisclosureButton from "#lib/collector/DisclosureButton.svelte";
  import { humanInterval } from "#lib/collector/interval";
  import IntervalSelect from "#lib/collector/IntervalSelect.svelte";
  import PathField from "#lib/collector/PathField.svelte";
  import { sourceSubtitle } from "#lib/collector/sourceKind";
  import SourceTypeFields from "#lib/collector/SourceTypeFields.svelte";
  import { gotoCollectorTab, gotoCollectorToolCommand } from "#lib/collector/tab";
  import { toolReadiness, videoSetupCommand, type Capability } from "#lib/collector/tools";
  import { m } from "#lib/paraglide/messages.js";
  import { getApp } from "#lib/store.svelte";
  import type { SourceConfig, SourceKind } from "#lib/tauri";

  const app = getApp();

  let { onDone, onCancel }: { onDone?: () => void; onCancel?: () => void } = $props();

  const WIZARD_STEPS = $derived([
    { n: 1, label: m.addsource_step_source() },
    { n: 2, label: m.addsource_step_details() },
    { n: 3, label: m.addsource_step_done() },
  ]);

  interface WizardKind {
    kind: string;
    icon: UiIcon;
    title: string;
    description: string;
    type: SourceKind;
    name: string;
    interval: number;
  }

  const WIZARD_KINDS: WizardKind[] = $derived([
    {
      kind: "folder",
      icon: Folder,
      title: m.addsource_kind_folder_title(),
      description: m.addsource_kind_folder_description(),
      type: "folder",
      name: "inbox",
      interval: 300,
    },
    {
      kind: "vault",
      icon: NotebookPen,
      title: m.addsource_kind_vault_title(),
      description: m.addsource_kind_vault_description(),
      type: "folder",
      name: "vault",
      interval: 300,
    },
    {
      kind: "maildir",
      icon: Mail,
      title: m.addsource_kind_maildir_title(),
      description: m.addsource_kind_maildir_description(),
      type: "maildir",
      name: "mail",
      interval: 300,
    },
    {
      kind: "rss",
      icon: Rss,
      title: m.addsource_kind_rss_title(),
      description: m.addsource_kind_rss_description(),
      type: "rss",
      name: "feed",
      interval: 1800,
    },
    {
      kind: "imap",
      icon: Inbox,
      title: m.addsource_kind_imap_title(),
      description: m.addsource_kind_imap_description(),
      type: "imap",
      name: "imap",
      interval: 300,
    },
    {
      kind: "youtube_api",
      icon: Youtube,
      title: m.addsource_kind_youtube_title(),
      description: m.addsource_kind_youtube_description(),
      type: "youtube_api",
      name: "youtube-channel",
      interval: 3600,
    },
  ]);

  // Deep links may carry ?step=0..2 (0 = source picker).
  const initialStep = Number(page.url.searchParams.get("step")) || 0;
  let wizardStep = $state(initialStep >= 0 && initialStep <= 2 ? initialStep : 0);

  // Step transitions unmount the clicked button; move focus to the new
  // step's container instead of stranding keyboard users on <body>.
  async function focusWizardStep(): Promise<void> {
    await tick();
    document.querySelector<HTMLElement>("[data-wizard-heading]")?.focus();
  }
  let wizardSource = $state<SourceConfig>({} as SourceConfig);
  let wizardKind = $state("");
  let selectedFormats = $state<string[]>([]);
  let advancedOpen = $state(false);

  // Tool availability for the format tiles, read reactively from the
  // config so returning from Settings (where tools can be edited)
  // updates which tiles are enabled (see tileEnabledByValue below).

  const FORMAT_TILES: {
    value: string;
    label: string;
    examples: string;
    icon: UiIcon;
    ext: string[];
    disabledReason?: string;
    command?: Capability;
  }[] = $derived([
    {
      value: "notes",
      label: m.addsource_format_notes_label(),
      examples: m.addsource_format_notes_examples(),
      icon: NotebookPen,
      ext: ["md", "markdown", "txt"],
    },
    {
      value: "documents",
      label: m.addsource_format_documents_label(),
      examples: m.addsource_format_documents_examples(),
      icon: FileText,
      ext: ["pdf", "docx", "epub", "odt"],
    },
    {
      value: "videos",
      label: m.addsource_format_videos_label(),
      examples: m.addsource_format_videos_examples(),
      icon: Video,
      ext: ["mp4", "mov", "webm", "mkv"],
      disabledReason: m.addsource_format_videos_disabled_reason(),
      command: "extract_audio",
    },
    {
      value: "images",
      label: m.addsource_format_images_label(),
      examples: m.addsource_format_images_examples(),
      icon: FileImage,
      ext: ["png", "jpg", "jpeg", "gif", "webp"],
      disabledReason: m.addsource_format_images_disabled_reason(),
      command: "ocr_image",
    },
    {
      value: "audio",
      label: m.addsource_format_audio_label(),
      examples: m.addsource_format_audio_examples(),
      icon: FileAudio,
      ext: ["mp3", "m4a", "wav", "ogg"],
      disabledReason: m.addsource_format_audio_disabled_reason(),
      command: "transcribe",
    },
  ]);

  // Per-tile availability from the configured tools. Notes & text and
  // Documents are always enabled (embedded-text extraction is built in);
  // the rest need external tools configured in Settings → Advanced tools.
  const tileEnabledByValue = $derived.by<Record<string, boolean>>(() => {
    const readiness = toolReadiness(app.config?.tools);
    return {
      notes: true,
      documents: true,
      videos: readiness.video,
      images: readiness.ocrImage,
      audio: readiness.audio,
    };
  });

  function tileEnabled(value: string): boolean {
    return tileEnabledByValue[value] ?? true;
  }

  function recomputeFormatRules(): void {
    if (wizardKind !== "folder" && wizardKind !== "vault") return;
    // Rules are built from selected ∩ enabled only, so a tile that was
    // selected and later became disabled (tools changed in Settings
    // mid-wizard) drops out silently. Defensive fallback: if that
    // intersection is empty (seeding/toggle guards should prevent it —
    // notes/documents are always enabled), fall back to all enabled
    // tiles' rules rather than a path_glob catch-all.
    const enabledSelected = selectedFormats.filter((value) => tileEnabled(value));
    const effective =
      enabledSelected.length === 0
        ? FORMAT_TILES.filter((tile) => tileEnabled(tile.value)).map((tile) => tile.value)
        : enabledSelected;
    wizardSource.rules = FORMAT_TILES.filter((tile) => effective.includes(tile.value)).map((tile) =>
      wizardKind === "vault" && tile.value === "notes"
        ? { ext: [...tile.ext], source_type: "note" }
        : { ext: [...tile.ext] },
    );
  }

  function toggleFormat(value: string): void {
    if (!tileEnabled(value)) return;
    if (selectedFormats.includes(value)) {
      // Clicking the only enabled selected tile is a no-op: the
      // selection must never become empty via the UI.
      if (selectedFormats.filter((v) => tileEnabled(v)).length === 1) return;
      selectedFormats = selectedFormats.filter((v) => v !== value);
    } else {
      selectedFormats = [...selectedFormats, value];
    }
    recomputeFormatRules();
  }

  const wizardMissing = $derived.by<string[]>(() => {
    const src = wizardSource ?? {};
    const filled = (value: unknown): boolean =>
      typeof value === "string" && value.trim().length > 0;
    const missing: string[] = [];
    const need = (value: unknown, label: string): void => {
      if (!filled(value)) missing.push(label);
    };
    switch (wizardKind) {
      case "folder":
      case "vault":
      case "maildir":
        need(src.path, m.addsource_missing_folder_path());
        break;
      case "rss":
        if (!filled(src.url) && !filled(src.path)) missing.push(m.addsource_missing_feed());
        break;
      case "imap":
        need(src.host, m.addsource_missing_mail_server());
        need(src.username, m.addsource_missing_username());
        need(src.password_env, m.addsource_missing_password_setting());
        need(src.mailbox, m.addsource_missing_mailbox());
        break;
      case "youtube_api":
        need(src.channel_id, m.addsource_missing_channel_id());
        need(src.api_key_env, m.addsource_missing_api_key_setting());
        break;
    }
    return missing;
  });
  const wizardDetailsValid = $derived(wizardMissing.length === 0);

  function selectWizardKind(entry: WizardKind): void {
    wizardKind = entry.kind;
    const base: SourceConfig = {
      type: entry.type,
      name: entry.name,
      interval_secs: entry.interval,
      rules: [],
      pdf_passwords: {},
    };
    switch (entry.kind) {
      case "folder":
        wizardSource = {
          ...base,
          path: "~/Documents",
          id_prefix: "file",
          recursive: true,
          rules: [{ path_glob: "*", ext: [] }],
        };
        break;
      case "vault":
        wizardSource = {
          ...base,
          path: "~/Documents",
          id_prefix: "vault",
          recursive: true,
          rules: [
            { filename_glob: "*.md", source_type: "note", ext: [] },
            { filename_glob: "*.markdown", source_type: "note", ext: [] },
          ],
        };
        break;
      case "maildir":
        wizardSource = { ...base, path: "~/Maildir" };
        break;
      case "rss":
        wizardSource = { ...base, url: "", path: "" };
        break;
      case "imap":
        wizardSource = {
          ...base,
          host: "",
          port: 993,
          tls: true,
          username: "",
          password_env: "",
          mailbox: "INBOX",
        };
        break;
      case "youtube_api":
        wizardSource = { ...base, channel_id: "", api_key_env: "YOUTUBE_API_KEY" };
        break;
      default:
        wizardSource = base;
        break;
    }
    selectedFormats =
      entry.kind === "folder"
        ? FORMAT_TILES.filter((tile) => tileEnabled(tile.value)).map((tile) => tile.value)
        : entry.kind === "vault"
          ? ["notes"]
          : [];
    if (entry.kind === "folder" || entry.kind === "vault") recomputeFormatRules();
  }

  async function browseWizard(): Promise<void> {
    await app.browseSource(wizardSource);
  }

  function wizardKindTitle(): string {
    return WIZARD_KINDS.find((entry) => entry.kind === wizardKind)?.title ?? wizardKind;
  }

  function wizardSummary(): { label: string; target: string } {
    const target = sourceSubtitle(wizardSource) || "—";
    if (wizardSource.type === "imap") return { label: m.addsource_summary_mail_server(), target };
    if (wizardSource.type === "youtube_api")
      return { label: m.addsource_summary_channel_id(), target };
    if (wizardSource.type === "rss") return { label: m.addsource_summary_feed(), target };
    return { label: m.addsource_summary_folder(), target };
  }

  function onFinishWizard(mode: "start" | "finish"): void {
    if (!app.config || !wizardKind) return;
    app.finishWizard(wizardSource, mode, {
      onDone: (saved) => {
        if (!saved) return;
        wizardSource = {} as SourceConfig;
        wizardKind = "";
        if (onDone) onDone();
        else gotoCollectorTab("sources");
      },
    });
  }
</script>

{#if !app.config}
  <Panel>
    <p class="text-muted flex items-center gap-2 text-sm">
      <Spinner />
      {m.addsource_loading_config()}
    </p>
  </Panel>
{:else}
  <div class="space-y-4">
    <Panel class="relative">
      {#if onCancel}
        <IconButton
          size="md"
          class="absolute top-3 right-3 z-10 shrink-0"
          aria-label={m.addsource_close()}
          title={m.addsource_close()}
          onclick={onCancel}><X class="size-4" aria-hidden="true" /></IconButton
        >
      {/if}
      <div class="pr-10">
        <h2 class="text-base font-semibold">{m.addsource_title()}</h2>
        <ol
          class="mt-4 flex items-center gap-2 text-sm"
          aria-label={m.addsource_setup_steps_aria()}
        >
          {#each WIZARD_STEPS as step, idx (step.n)}
            <li
              aria-current={wizardStep === idx ? "step" : undefined}
              class="flex shrink-0 items-center gap-2"
            >
              <span
                aria-hidden="true"
                class={[
                  "flex size-6 items-center justify-center rounded-full border text-xs font-semibold",
                  wizardStep === idx
                    ? "border-accent bg-accent text-canvas"
                    : wizardStep > idx
                      ? "border-accent bg-accent-soft text-ink"
                      : "border-line text-muted",
                ]}
              >
                {#if wizardStep > idx}
                  <Check class="size-3.5" />
                {:else}
                  {step.n}
                {/if}
              </span>
              <span class={wizardStep === idx ? "text-ink font-semibold" : "text-muted"}
                >{step.label}</span
              >
            </li>
            {#if idx < WIZARD_STEPS.length - 1}
              <li aria-hidden="true" class="min-w-4 flex-1">
                <span class="bg-line block h-px w-full"></span>
              </li>
            {/if}
          {/each}
        </ol>
      </div>

      {#if wizardStep === 0}
        <div class="mt-4 space-y-4 outline-none" tabindex="-1" data-wizard-heading>
          <p class="text-muted text-sm">
            {m.addsource_step1_hint()}
          </p>
          <div class="grid gap-3 sm:grid-cols-2">
            {#each WIZARD_KINDS as entry (entry.kind)}
              {const KindIcon = $derived(entry.icon)}
              <button
                type="button"
                aria-pressed={wizardKind === entry.kind}
                onclick={() => {
                  selectWizardKind(entry);
                  wizardStep = 1;
                  void focusWizardStep();
                }}
                class={[
                  "bg-canvas focus-visible:outline-accent cursor-pointer rounded-lg border p-4 text-left transition-colors focus-visible:outline-2 focus-visible:outline-offset-2",
                  wizardKind === entry.kind
                    ? "border-accent ring-accent/40 ring-2"
                    : "border-line hover:border-accent/60",
                ]}
              >
                <span class="flex items-center gap-2">
                  <KindIcon class="text-accent size-5 shrink-0" aria-hidden="true" />
                  <span class="font-semibold">{entry.title}</span>
                </span>
                <span class="text-muted mt-1 block text-sm">{entry.description}</span>
                <span class="text-muted mt-2 block text-sm">{humanInterval(entry.interval)}</span>
              </button>
            {/each}
          </div>
        </div>
      {:else if wizardStep === 1}
        <div class="mt-4 space-y-4 outline-none" tabindex="-1" data-wizard-heading>
          <p class="text-muted text-sm">
            {m.addsource_step2_hint()}
          </p>

          <Field label={m.addsource_name_label()} hint={m.addsource_name_hint()}>
            <input bind:value={wizardSource.name} />
          </Field>

          {#if wizardKind === "folder" || wizardKind === "vault" || wizardKind === "maildir"}
            <PathField
              id="wizard-path"
              label={wizardKind === "maildir"
                ? m.addsource_mail_folder_label()
                : m.addsource_folder_to_watch_label()}
              bind:value={wizardSource.path}
              hint={m.addsource_path_hint()}
              browse={() => void browseWizard()}
            />
          {:else if wizardKind === "rss"}
            <div class="space-y-3">
              <Field label={m.addsource_feed_url()} hint={m.addsource_feed_url_hint()}>
                <input bind:value={wizardSource.url} placeholder="https://example.com/feed.xml" />
              </Field>
              <PathField
                id="wizard-rss-path"
                label={m.addsource_feed_file_label()}
                placeholder="~/feeds/feed.xml"
                bind:value={wizardSource.path}
                browse={() => void browseWizard()}
              />
            </div>
          {:else if wizardKind === "imap" || wizardKind === "youtube_api"}
            <SourceTypeFields source={wizardSource} />
          {/if}

          {#if wizardKind === "folder" || wizardKind === "vault"}
            <div>
              <h3 class="text-sm font-semibold">{m.addsource_what_to_save()}</h3>
              <div class="mt-2 grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
                {#each FORMAT_TILES as tile (tile.value)}
                  {const TileIcon = $derived(tile.icon)}
                  <div
                    class={[
                      "bg-canvas focus-within:outline-accent rounded-lg border focus-within:outline-2 focus-within:outline-offset-2",
                      selectedFormats.includes(tile.value) && tileEnabled(tile.value)
                        ? "border-accent ring-accent/40 ring-2"
                        : "border-line hover:border-accent/60",
                    ]}
                  >
                    <button
                      type="button"
                      disabled={!tileEnabled(tile.value)}
                      title={tileEnabled(tile.value) ? undefined : tile.disabledReason}
                      aria-pressed={selectedFormats.includes(tile.value) && tileEnabled(tile.value)}
                      onclick={() => toggleFormat(tile.value)}
                      class="w-full cursor-pointer rounded-lg p-4 text-left transition-colors focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-60"
                    >
                      <span class="flex items-center gap-2">
                        <TileIcon class="text-accent size-5 shrink-0" aria-hidden="true" />
                        <span class="font-semibold">{tile.label}</span>
                      </span>
                      <span class="text-muted mt-1 block text-sm"
                        >{tileEnabled(tile.value) ? tile.examples : tile.disabledReason}</span
                      >
                    </button>
                    {#if !tileEnabled(tile.value)}
                      <div class="px-4 pb-4">
                        <Button
                          variant="secondary"
                          size="sm"
                          onclick={() => {
                            const command =
                              tile.value === "videos"
                                ? videoSetupCommand(app.config?.tools)
                                : tile.command;
                            if (command) gotoCollectorToolCommand(command);
                          }}>{m.addsource_add_in_settings()}</Button
                        >
                      </div>
                    {/if}
                  </div>
                {/each}
              </div>
              {#if selectedFormats.filter((v) => tileEnabled(v)).length === 1}
                <p class="text-muted text-xs">{m.addsource_at_least_one_format()}</p>
              {/if}
            </div>
          {/if}

          <Field label={m.addsource_check_automatically()}>
            <IntervalSelect
              label={m.addsource_check_automatically()}
              bind:value={wizardSource.interval_secs}
            />
          </Field>

          <DisclosureButton
            bind:expanded={advancedOpen}
            label={m.addsource_advanced_settings()}
            detail={m.addsource_advanced_detail()}
          />
          {#if advancedOpen}
            <div class="space-y-3">
              {#if wizardKind === "folder" || wizardKind === "vault"}
                <Switch
                  title={m.addsource_recursive_title()}
                  description={m.addsource_recursive_description()}
                  checked={wizardSource.recursive !== false}
                  onchange={(value) => (wizardSource.recursive = value)}
                />
              {/if}
              {#if wizardKind === "rss"}
                <div class="grid gap-3 sm:grid-cols-2">
                  <Switch
                    title={m.addsource_fetch_article_title()}
                    description={m.addsource_fetch_article_description()}
                    checked={wizardSource.fetch_article === true}
                    onchange={(value) => (wizardSource.fetch_article = value)}
                  />
                  <Switch
                    title={m.addsource_transcribe_title()}
                    description={m.addsource_transcribe_description()}
                    checked={wizardSource.transcribe === true}
                    onchange={(value) => (wizardSource.transcribe = value)}
                  />
                </div>
              {/if}
              {#if wizardKind === "youtube_api"}
                <Switch
                  title={m.addsource_fetch_subtitles_title()}
                  description={m.addsource_fetch_subtitles_description()}
                  checked={wizardSource.fetch_transcripts === true}
                  onchange={(value) => (wizardSource.fetch_transcripts = value)}
                />
              {/if}
            </div>
          {/if}

          <div class="border-line flex items-center justify-between border-t pt-4">
            <Button
              variant="ghost"
              onclick={() => {
                wizardStep = 0;
                void focusWizardStep();
              }}>{m.addsource_back()}</Button
            >
            <Button
              variant="primary"
              disabled={!wizardDetailsValid || app.busy !== null}
              onclick={() => {
                wizardStep = 2;
                void focusWizardStep();
              }}>{m.addsource_continue()}</Button
            >
          </div>
          {#if !wizardDetailsValid}
            <p class="text-muted text-xs">
              {m.addsource_still_needed({ missing: wizardMissing.join(", ") })}
            </p>
          {/if}
        </div>
      {:else}
        {@const summary = wizardSummary()}
        <div class="mt-4 space-y-4 outline-none" tabindex="-1" data-wizard-heading>
          <dl class="space-y-2 text-sm">
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">{m.addsource_sending_to()}</dt>
              <dd class="min-w-0 font-mono break-all">{app.config.server?.url || "—"}</dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">{m.addsource_summary_source()}</dt>
              <dd>
                {wizardKindTitle()} — {wizardSource.name ?? "—"}
              </dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">{summary.label}</dt>
              <dd class="min-w-0 font-mono break-all">{summary.target}</dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">{m.addsource_check_automatically()}</dt>
              <dd>{humanInterval(wizardSource.interval_secs ?? 300)}</dd>
            </div>
          </dl>

          {#if app.wizardChecked === false}
            <p class="text-err text-sm">
              {m.addsource_check_failed_warning()}
            </p>
          {/if}
          <CheckResultsList results={app.checkResults} />

          <div>
            <Button
              variant="ghost"
              size="sm"
              disabled={app.busy !== null}
              onclick={() => app.doCheck()}
              ><Check
                class="size-4 shrink-0"
                aria-hidden="true"
              />{m.addsource_check_connection()}</Button
            >
          </div>

          <div class="border-line flex flex-wrap items-center gap-2 border-t pt-4">
            <Button
              variant="primary"
              disabled={app.busy !== null || !wizardDetailsValid}
              onclick={() => onFinishWizard("start")}
              ><Play
                class="size-4 shrink-0"
                aria-hidden="true"
              />{m.addsource_save_and_start()}</Button
            >
            <Button
              variant="ghost"
              disabled={app.busy !== null || !wizardDetailsValid}
              onclick={() => onFinishWizard("finish")}>{m.addsource_save_only()}</Button
            >
            <BusyLabel />
          </div>
          <div class="flex justify-start">
            <Button
              variant="ghost"
              onclick={() => {
                wizardStep = 1;
                void focusWizardStep();
              }}>{m.addsource_back()}</Button
            >
          </div>
        </div>
      {/if}
    </Panel>
  </div>
{/if}
