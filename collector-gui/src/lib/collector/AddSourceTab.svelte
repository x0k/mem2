<script lang="ts">
  import { page } from "$app/state";
  import { Badge, Button, Field, IconButton, Panel, Spinner, Switch, type UiIcon } from "mem2-ui";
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

  import { getApp } from "../store.svelte";
  import type { SourceConfig } from "../tauri";
  import { gotoCollectorTab } from "./tab";

  const app = getApp();

  let { onDone, onCancel }: { onDone?: () => void; onCancel?: () => void } = $props();

  const WIZARD_STEPS = [
    { n: 1, label: "Source" },
    { n: 2, label: "Details" },
    { n: 3, label: "Done" },
  ];

  interface WizardKind {
    kind: string;
    icon: UiIcon;
    title: string;
    description: string;
    type: string;
    name: string;
    interval: number;
  }

  const WIZARD_KINDS: WizardKind[] = [
    {
      kind: "folder",
      icon: Folder,
      title: "Folder of files",
      description: "Collect documents from a folder on this machine.",
      type: "folder",
      name: "inbox",
      interval: 300,
    },
    {
      kind: "vault",
      icon: NotebookPen,
      title: "Obsidian vault / notes",
      description: "Markdown notes (*.md, *.markdown) from a vault folder.",
      type: "folder",
      name: "vault",
      interval: 300,
    },
    {
      kind: "maildir",
      icon: Mail,
      title: "Mail folder",
      description: "Email stored in folders on this computer.",
      type: "maildir",
      name: "mail",
      interval: 300,
    },
    {
      kind: "rss",
      icon: Rss,
      title: "News feed or podcast",
      description:
        "A web address that updates itself — a blog, news site or podcast. Or a feed file saved on this computer.",
      type: "rss",
      name: "feed",
      interval: 1800,
    },
    {
      kind: "imap",
      icon: Inbox,
      title: "Email inbox on a server",
      description: "mem2 signs in to your mailbox and saves new messages.",
      type: "imap",
      name: "imap",
      interval: 300,
    },
    {
      kind: "youtube_api",
      icon: Youtube,
      title: "YouTube channel",
      description: "New videos from a YouTube channel, checked automatically.",
      type: "youtube_api",
      name: "youtube-channel",
      interval: 3600,
    },
  ];

  const INTERVAL_PRESETS: { value: number; label: string }[] = [
    { value: 300, label: "Every 5 minutes" },
    { value: 900, label: "Every 15 minutes" },
    { value: 1800, label: "Every 30 minutes" },
    { value: 3600, label: "Every hour" },
    { value: 21600, label: "Every 6 hours" },
    { value: 86400, label: "Every day" },
  ];

  function humanInterval(seconds: number): string {
    switch (seconds) {
      case 300:
        return "every 5 minutes";
      case 900:
        return "every 15 minutes";
      case 1800:
        return "every 30 minutes";
      case 3600:
        return "every hour";
      case 21600:
        return "every 6 hours";
      case 86400:
        return "every day";
      default:
        return `every ${seconds} seconds`;
    }
  }

  function isPresetInterval(seconds: number | null | undefined): boolean {
    return typeof seconds === "number" && INTERVAL_PRESETS.some((p) => p.value === seconds);
  }

  function setWizardIntervalPreset(raw: string): void {
    if (raw === "custom") {
      wizardSource.interval_secs ??= 300;
    } else {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) wizardSource.interval_secs = parsed;
    }
  }

  function plainCheckLabel(label: string): string {
    const lower = label.toLowerCase();
    if (lower.startsWith("mem2 server")) return "Your mem2 server";
    if (lower.includes("token env")) return "Sign-in key";
    if (lower.includes("stt api")) return "Speech-to-text service";
    if (lower.includes("config")) return "Settings file";
    if (lower.startsWith("feed ")) return `News feed ${label.slice(5)}`.trim();
    if (lower.startsWith("imap ")) return `Email inbox ${label.slice(5)}`.trim();
    if (lower.startsWith("youtube api ")) return `YouTube channel ${label.slice(12)}`.trim();
    return label;
  }

  // Old `?step=` values counted the removed server step first (1 = source
  // picker), so shift valid old values down one; anything else (including
  // the old server step 0 and out-of-range values) starts at the picker.
  const initialStep = Number(page.url.searchParams.get("step")) || 0;
  let wizardStep = $state(initialStep >= 1 && initialStep <= 3 ? initialStep - 1 : 0);
  let wizardSource = $state<SourceConfig>({} as SourceConfig);
  let wizardKind = $state("");
  let selectedFormats = $state<string[]>([]);
  let advancedOpen = $state(false);

  // Tool availability for the format tiles, read reactively from the
  // config so returning from Settings (where tools can be edited)
  // updates which tiles are enabled.
  const toolsCommands = $derived(app.config?.tools?.commands ?? {});
  const sttUrl = $derived(app.config?.tools?.stt?.url ?? "");

  const FORMAT_TILES: {
    value: string;
    label: string;
    examples: string;
    icon: UiIcon;
    ext: string[];
    disabledReason?: string;
    command?: string;
  }[] = [
    {
      value: "notes",
      label: "Notes & text",
      examples: "Markdown, plain text",
      icon: NotebookPen,
      ext: ["md", "markdown", "txt"],
    },
    {
      value: "documents",
      label: "Documents",
      examples: "PDF, Word, EPUB, ODT",
      icon: FileText,
      ext: ["pdf", "docx", "epub", "odt"],
    },
    {
      value: "videos",
      label: "Videos",
      examples: "MP4, MOV, WebM, MKV",
      icon: Video,
      ext: ["mp4", "mov", "webm", "mkv"],
      disabledReason: "Needs video tools (ffmpeg / subtitles)",
      command: "extract_audio",
    },
    {
      value: "images",
      label: "Images",
      examples: "PNG, JPEG, GIF, WebP",
      icon: FileImage,
      ext: ["png", "jpg", "jpeg", "gif", "webp"],
      disabledReason: "Needs an OCR tool (tesseract)",
      command: "ocr_image",
    },
    {
      value: "audio",
      label: "Audio",
      examples: "MP3, M4A, WAV, OGG",
      icon: FileAudio,
      ext: ["mp3", "m4a", "wav", "ogg"],
      disabledReason: "Needs speech-to-text",
      command: "transcribe",
    },
  ];

  // Per-tile availability from the configured tools. Notes & text and
  // Documents are always enabled (embedded-text extraction is built in);
  // the rest need external tools configured in Settings → Advanced tools.
  const tileEnabledByValue = $derived.by<Record<string, boolean>>(() => {
    const hasCommand = (name: string): boolean => {
      const command = toolsCommands[name];
      return typeof command === "string" && command.trim().length > 0;
    };
    const canTranscribe = hasCommand("transcribe") || sttUrl.trim().length > 0;
    return {
      notes: true,
      documents: true,
      videos: hasCommand("extract_subtitles") || (hasCommand("extract_audio") && canTranscribe),
      images: hasCommand("ocr_image"),
      audio: canTranscribe,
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

  const wizardDetailsValid = $derived.by(() => {
    const src = wizardSource ?? {};
    const filled = (value: unknown): boolean =>
      typeof value === "string" && value.trim().length > 0;
    switch (wizardKind) {
      case "folder":
      case "vault":
      case "maildir":
        return filled(src.path);
      case "rss":
        return filled(src.url) || filled(src.path);
      case "imap":
        return (
          filled(src.host) &&
          filled(src.username) &&
          filled(src.password_env) &&
          filled(src.mailbox)
        );
      case "youtube_api":
        return filled(src.channel_id) && filled(src.api_key_env);
      default:
        return false;
    }
  });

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

  function wizardSummaryTarget(): string {
    if (wizardSource.type === "imap") return wizardSource.host || "—";
    if (wizardSource.type === "youtube_api") return wizardSource.channel_id || "—";
    if (wizardSource.type === "rss") return wizardSource.url || wizardSource.path || "—";
    return wizardSource.path || "—";
  }

  function onFinishWizard(mode: "start" | "run-once" | "finish"): void {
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
      <Spinner /> Loading configuration…
    </p>
  </Panel>
{:else}
  <div class="space-y-4">
    <Panel class="relative">
      {#if onCancel}
        <IconButton
          class="absolute top-3 right-3 z-10 shrink-0"
          aria-label="Close and go back to sources"
          title="Close and go back to sources"
          onclick={onCancel}><X class="size-4" aria-hidden="true" /></IconButton
        >
      {/if}
      <div class="pr-10">
        <h2 class="text-base font-semibold">Add a source</h2>
        <ol class="mt-4 flex items-center gap-2 text-sm" aria-label="Setup steps">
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
        <div class="mt-4 space-y-4">
          <p class="text-muted text-sm">
            Choose what mem2 should keep an eye on. You can add more later in Sources.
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
                }}
                class={[
                  "bg-canvas focus-visible:outline-accent cursor-pointer rounded-lg border p-4 text-left transition-colors focus-visible:outline-2 focus-visible:outline-offset-2",
                  wizardKind === entry.kind
                    ? "border-accent ring-accent/40 ring-2"
                    : "border-line hover:border-accent/60",
                ]}
              >
                <KindIcon class="text-accent mb-2 block size-5 shrink-0" aria-hidden="true" />
                <span class="block font-semibold">{entry.title}</span>
                <span class="text-muted mt-1 block text-sm">{entry.description}</span>
                <span class="text-muted mt-2 block text-sm">{humanInterval(entry.interval)}</span>
              </button>
            {/each}
          </div>
        </div>
      {:else if wizardStep === 1}
        <div class="mt-4 space-y-4">
          <p class="text-muted text-sm">
            Fill in what mem2 needs to reach this source. Anything else can be changed later in
            Sources.
          </p>

          <Field label="Name" hint="A label you'll recognise in activity. Example: My notes vault.">
            <input bind:value={wizardSource.name} />
          </Field>

          {#if wizardKind === "folder" || wizardKind === "vault" || wizardKind === "maildir"}
            <div>
              <span id="wizard-path-label" class="text-muted text-[13px]"
                >{wizardKind === "maildir" ? "Mail folder" : "Folder to watch"}</span
              >
              <div class="mt-1.5 flex items-stretch gap-2">
                <input
                  class="field min-w-0 flex-1"
                  aria-labelledby="wizard-path-label"
                  bind:value={wizardSource.path}
                  placeholder="~/Documents"
                />
                <Button
                  class="shrink-0 self-stretch"
                  disabled={app.busy !== null}
                  onclick={() => void browseWizard()}>Browse…</Button
                >
              </div>
              <p class="text-muted mt-1.5 text-xs leading-5">
                The place mem2 watches for new items. Use Browse to pick it.
              </p>
            </div>
          {:else if wizardKind === "rss"}
            <div class="space-y-3">
              <Field
                label="Feed URL"
                hint="The feed's web address. Leave empty if using the feed file below."
              >
                <input bind:value={wizardSource.url} placeholder="https://example.com/feed.xml" />
              </Field>
              <div>
                <span id="wizard-rss-path-label" class="text-muted text-[13px]"
                  >Local feed file (optional)</span
                >
                <div class="mt-1.5 flex items-stretch gap-2">
                  <input
                    class="field min-w-0 flex-1"
                    aria-labelledby="wizard-rss-path-label"
                    bind:value={wizardSource.path}
                    placeholder="~/feeds/feed.xml"
                  />
                  <Button
                    class="shrink-0 self-stretch"
                    disabled={app.busy !== null}
                    onclick={() => void browseWizard()}>Browse…</Button
                  >
                </div>
              </div>
            </div>
          {:else if wizardKind === "imap"}
            <div class="grid gap-3 sm:grid-cols-2">
              <Field label="Mail server" hint="Example: imap.example.com">
                <input bind:value={wizardSource.host} placeholder="imap.example.com" />
              </Field>
              <Field label="Email address or username">
                <input
                  bind:value={wizardSource.username}
                  autocomplete="username"
                  placeholder="you@example.com"
                />
              </Field>
              <Field
                label="Password setting"
                hint="Type the NAME of the setting that holds your mailbox password — not the password itself. Example: MEM2_IMAP_PASSWORD"
              >
                <input bind:value={wizardSource.password_env} placeholder="MEM2_IMAP_PASSWORD" />
              </Field>
              <Field label="Mailbox name" hint="Usually INBOX">
                <input bind:value={wizardSource.mailbox} placeholder="INBOX" />
              </Field>
            </div>
          {:else if wizardKind === "youtube_api"}
            <div class="grid gap-3 sm:grid-cols-2">
              <Field
                label="Channel ID"
                hint="Starts with UC… — copied from the channel's About page."
              >
                <input bind:value={wizardSource.channel_id} placeholder="UC…" />
              </Field>
              <Field
                label="YouTube API key setting"
                hint="Name of the setting holding your YouTube API key — not the key itself. Example: YOUTUBE_API_KEY"
              >
                <input bind:value={wizardSource.api_key_env} placeholder="YOUTUBE_API_KEY" />
              </Field>
            </div>
          {/if}

          {#if wizardKind === "folder" || wizardKind === "vault"}
            <div>
              <h3 class="text-sm font-semibold">What to save</h3>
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
                      <TileIcon class="text-accent mb-2 block size-5 shrink-0" aria-hidden="true" />
                      <span class="block font-semibold">{tile.label}</span>
                      <span class="text-muted mt-1 block text-sm"
                        >{tileEnabled(tile.value) ? tile.examples : tile.disabledReason}</span
                      >
                    </button>
                    {#if !tileEnabled(tile.value)}
                      <div class="px-4 pb-4">
                        <Button
                          variant="ghost"
                          size="sm"
                          onclick={() => {
                            if (tile.command) app.openSettingsToCommand(tile.command);
                          }}>Add in Settings</Button
                        >
                      </div>
                    {/if}
                  </div>
                {/each}
              </div>
            </div>
          {/if}

          <Field label="Check automatically">
            <div class="flex items-center gap-2">
              <select
                aria-label="Check automatically"
                value={isPresetInterval(wizardSource.interval_secs)
                  ? String(wizardSource.interval_secs)
                  : "custom"}
                onchange={(event) => setWizardIntervalPreset(event.currentTarget.value)}
              >
                {#each INTERVAL_PRESETS as preset (preset.value)}
                  <option value={String(preset.value)}>{preset.label}</option>
                {/each}
                <option value="custom">Custom…</option>
              </select>
              {#if !isPresetInterval(wizardSource.interval_secs)}
                <input
                  type="number"
                  min="1"
                  class="field w-24"
                  aria-label="Custom interval in seconds"
                  bind:value={wizardSource.interval_secs}
                />
                <span class="text-muted text-sm">seconds</span>
              {/if}
            </div>
          </Field>

          <button
            type="button"
            class="border-line bg-canvas flex w-full cursor-pointer items-center gap-2 rounded-md border px-3 py-2 text-left"
            aria-expanded={advancedOpen}
            onclick={() => (advancedOpen = !advancedOpen)}
          >
            <span class="text-muted w-4 shrink-0 text-center text-xs" aria-hidden="true"
              >{advancedOpen ? "▼" : "▶"}</span
            >
            <span class="font-semibold">Advanced settings</span>
            <span class="text-muted text-xs">Optional extras for this kind of source.</span>
          </button>
          {#if advancedOpen}
            <div class="space-y-3">
              {#if wizardKind === "folder" || wizardKind === "vault"}
                <Switch
                  title="Look inside subfolders"
                  description="Also collect files in folders inside this folder."
                  checked={wizardSource.recursive !== false}
                  onchange={(value) => (wizardSource.recursive = value)}
                />
              {/if}
              {#if wizardKind === "rss"}
                <div class="grid gap-3 sm:grid-cols-2">
                  <Switch
                    title="Get the full article page"
                    description="Fetch the full article page for each new item."
                    checked={wizardSource.fetch_article === true}
                    onchange={(value) => (wizardSource.fetch_article = value)}
                  />
                  <Switch
                    title="Turn speech into text"
                    description="When an episode has no transcript, download its audio and transcribe it."
                    checked={wizardSource.transcribe === true}
                    onchange={(value) => (wizardSource.transcribe = value)}
                  />
                </div>
              {/if}
              {#if wizardKind === "youtube_api"}
                <Switch
                  title="Get subtitles when available"
                  description="Also fetch published subtitles for each video."
                  checked={wizardSource.fetch_transcripts === true}
                  onchange={(value) => (wizardSource.fetch_transcripts = value)}
                />
              {/if}
            </div>
          {/if}

          <div class="border-line flex items-center justify-between border-t pt-4">
            <Button variant="ghost" onclick={() => (wizardStep = 0)}>Back</Button>
            <Button
              variant="primary"
              disabled={!wizardDetailsValid || app.busy !== null}
              onclick={() => (wizardStep = 2)}>Continue</Button
            >
          </div>
        </div>
      {:else}
        <div class="mt-4 space-y-4">
          <dl class="space-y-2 text-sm">
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">Sending to</dt>
              <dd class="min-w-0 font-mono break-all">{app.config.server?.url || "—"}</dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">Source</dt>
              <dd>
                {wizardKindTitle()} — {wizardSource.name ?? "—"}
              </dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">
                {wizardSource.type === "imap"
                  ? "Mail server"
                  : wizardSource.type === "youtube_api"
                    ? "Channel ID"
                    : wizardSource.type === "rss"
                      ? "Feed URL / path"
                      : "Folder to watch"}
              </dt>
              <dd class="min-w-0 font-mono break-all">{wizardSummaryTarget()}</dd>
            </div>
            <div class="flex flex-wrap gap-2">
              <dt class="text-muted w-36 shrink-0">Check automatically</dt>
              <dd>{humanInterval(wizardSource.interval_secs ?? 300)}</dd>
            </div>
          </dl>

          {#if app.wizardChecked === false}
            <p class="text-err text-sm">
              The last connection check failed — saving is still fine, and you can fix the
              connection in Settings.
            </p>
          {/if}
          {#if app.checkResults.length > 0}
            <ul class="space-y-2">
              {#each app.checkResults as result (result.label)}
                <li class="flex flex-wrap items-center gap-2">
                  <span class="font-medium">{plainCheckLabel(result.label)}</span>
                  <Badge variant={result.ok ? "accent" : "error"}
                    >{result.ok ? "Works" : "Problem"}</Badge
                  >
                  <span class="text-muted text-sm break-all">{result.message}</span>
                </li>
              {/each}
            </ul>
          {/if}

          <div>
            <Button
              variant="ghost"
              size="sm"
              disabled={app.busy !== null}
              onclick={() => app.doCheck()}
              ><Check class="size-4 shrink-0" aria-hidden="true" />Check connection</Button
            >
          </div>

          <div class="border-line flex flex-wrap items-center gap-2 border-t pt-4">
            <Button
              variant="primary"
              disabled={app.busy !== null || !wizardDetailsValid}
              onclick={() => onFinishWizard("start")}
              ><Play class="size-4 shrink-0" aria-hidden="true" />Save and start collecting</Button
            >
            <Button
              variant="ghost"
              disabled={app.busy !== null || !wizardDetailsValid}
              onclick={() => onFinishWizard("finish")}>Save only</Button
            >
            {#if app.busy}
              <span class="text-muted flex items-center gap-1.5 text-sm">
                <Spinner />
                {app.busy}…
              </span>
            {/if}
          </div>
          <div class="flex justify-start">
            <Button variant="ghost" onclick={() => (wizardStep = 1)}>Back</Button>
          </div>
        </div>
      {/if}
    </Panel>
  </div>
{/if}
