<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Alert, Button, ConfirmDialog } from "mem2-ui";
  import { uiString } from "mem2-ui/locale.js";
  import { localeManager } from "mem2-ui/locale.svelte.js";
  import { themeManager } from "mem2-ui/theme.svelte.js";
  import CircleCheckIcon from "~icons/lucide/circle-check";
  import CircleXIcon from "~icons/lucide/circle-x";
  import FolderOpenIcon from "~icons/lucide/folder-open";
  import PlusIcon from "~icons/lucide/plus";
  import SearchIcon from "~icons/lucide/search";
  import Settings from "~icons/lucide/settings";
  import CloseIcon from "~icons/lucide/x";

  import "../app.css";
  import ConnectionSetupDialog from "#lib/ConnectionSetupDialog.svelte";
  import { localeAdapter } from "#lib/locale";
  import { m } from "#lib/paraglide/messages.js";
  import SettingsDialog from "#lib/SettingsDialog.svelte";
  import { createAppStore, setApp } from "#lib/store.svelte";
  import { onPathDrop, setWindowTheme } from "#lib/tauri";
  import { themeAdapter } from "#lib/theme";

  const app = setApp(createAppStore());

  // The inline script in app.html already stamped data-theme, so this only
  // syncs the manager's state and starts persistence.
  void themeManager.init(themeAdapter);
  // Same for the locale: app.html stamped <html lang>; init detects via
  // Paraglide's strategies and installs the reactive getLocale override.
  void localeManager.init(localeAdapter);

  // Label fns are invoked in the template so they re-evaluate on a locale flip.
  const NAV_LINKS = [
    { href: "/", label: () => m.layout_nav_search(), icon: SearchIcon },
    { href: "/capture", label: () => m.layout_nav_capture(), icon: PlusIcon },
    { href: "/collector", label: () => m.layout_nav_collect(), icon: FolderOpenIcon },
  ] as const;

  let { children } = $props();

  function isActive(href: string): boolean {
    // Document detail pages belong to Search.
    if (href === "/")
      return page.url.pathname === "/" || page.url.pathname.startsWith("/document/");
    return page.url.pathname === href;
  }

  function focusSearch(): void {
    document.querySelector<HTMLInputElement>("#client-search")?.focus();
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (!((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k")) return;
    if (app.showConnectionDialog || app.settingsOpen) return;
    const target = event.target as HTMLElement | null;
    if (
      target?.closest("input, textarea, select, [contenteditable]") &&
      target.id !== "client-search"
    )
      return;
    event.preventDefault();
    if (page.url.pathname === "/") {
      requestAnimationFrame(focusSearch);
    } else {
      void goto(resolve("/")).then(() => requestAnimationFrame(focusSearch));
    }
  }

  function preventWindowDrag(event: DragEvent): void {
    event.preventDefault();
  }

  // Success toasts auto-dismiss after 5s; errors stay until manually
  // closed. Changing or dismissing the notice re-runs this effect, and
  // the teardown clears the pending timer so a new notice starts a
  // fresh countdown.
  $effect(() => {
    if (!app.notice) return;
    const timer = setTimeout(() => app.dismissSettlement(), 5000);
    return () => clearTimeout(timer);
  });

  // Native title-bar/chrome follows an explicit in-app choice; under
  // "system" (null) the OS decides, matching tokens.css.
  $effect(() => {
    const preference = themeManager.preference;
    void setWindowTheme(preference === "system" ? null : preference);
  });

  // Global file drop: queue the dropped paths for the Capture page (which
  // consumes them) and go there.
  $effect(() =>
    onPathDrop((event) => {
      if (event.payload.type === "drop" && event.payload.paths.length > 0) {
        app.queueCaptureDrop(event.payload.paths);
        void goto(resolve("/capture"));
      }
    }),
  );
</script>

<svelte:window
  onkeydown={handleKeydown}
  ondragover={preventWindowDrag}
  ondrop={preventWindowDrag}
/>

<a
  href="#main"
  class="focus:bg-panel sr-only focus:not-sr-only focus:absolute focus:top-4 focus:left-4 focus:z-50 focus:rounded-md focus:px-3 focus:py-2"
>
  {m.layout_skip_to_content()}
</a>

<div class="shell mx-auto flex h-dvh flex-col px-4 pt-6 pb-6 sm:px-6 lg:flex-row lg:gap-6">
  <header
    class="mb-6 flex flex-wrap items-center justify-between gap-3 lg:mb-0 lg:w-52 lg:shrink-0 lg:flex-col lg:items-stretch"
  >
    <a href={resolve("/")} class="text-ink flex items-center gap-2.5 hover:no-underline">
      <span
        aria-hidden="true"
        class="border-line bg-panel grid size-10 place-items-center rounded-[10px] border font-mono text-[17px] font-bold"
      >
        m2
      </span>
      <h1 class="text-xl font-semibold tracking-tight">mem2</h1>
    </a>

    <div class="flex flex-wrap items-center gap-2 lg:flex-1 lg:flex-col lg:items-stretch">
      <nav
        aria-label={m.layout_nav_main_aria_label()}
        class="flex flex-wrap gap-1 lg:flex-col lg:items-stretch lg:gap-2"
      >
        {#each NAV_LINKS as link (link.href)}
          {@const LinkIcon = link.icon}
          <a
            href={resolve(link.href)}
            aria-current={isActive(link.href) ? "page" : undefined}
            class={[
              "text-ink inline-flex items-center gap-2 rounded-md px-2.5 py-1 text-sm transition-colors lg:px-3 lg:py-2.5",
              isActive(link.href) ? "bg-panel" : "hover:bg-panel",
            ]}
          >
            <LinkIcon class="hidden size-4 shrink-0 lg:inline-block" aria-hidden="true" />
            {link.label()}
          </a>
        {/each}
      </nav>

      <Button
        variant="ghost"
        size="sm"
        class="lg:mt-auto lg:justify-start lg:px-3 lg:py-2.5 lg:text-sm"
        aria-label={m.layout_settings()}
        title={m.layout_settings()}
        onclick={() => app.openSettings()}
      >
        <Settings class="size-4 shrink-0" aria-hidden="true" />
        <span class="hidden lg:inline">{m.layout_settings()}</span>
      </Button>
    </div>
  </header>

  <main id="main" class="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
    <div class="flex min-h-0 flex-1 flex-col overflow-y-auto">{@render children()}</div>
  </main>
</div>

<ConnectionSetupDialog />
<SettingsDialog />
<ConfirmDialog
  defaultTitle={m.confirm_default_title()}
  defaultConfirmLabel={m.confirm_default_label()}
  defaultCancelLabel={m.confirm_default_cancel()}
/>
{#snippet toastDismiss()}
  <button
    type="button"
    class="text-muted hover:bg-err/15 hover:text-err grid size-6 shrink-0 cursor-pointer place-items-center rounded-md bg-transparent transition-colors"
    aria-label={uiString(localeManager.locale, "dismiss")}
    onclick={() => app.dismissSettlement()}
  >
    <CloseIcon class="size-4" aria-hidden="true" />
  </button>
{/snippet}

{#if app.error}
  <Alert floating variant="error">
    {#snippet icon()}
      <CircleXIcon class="text-err size-4 shrink-0" aria-hidden="true" />
    {/snippet}
    {#snippet action()}
      {@render toastDismiss()}
    {/snippet}
    {app.error}
  </Alert>
{/if}
{#if app.notice}
  <Alert floating variant="success">
    {#snippet icon()}
      <CircleCheckIcon class="text-ok size-4 shrink-0" aria-hidden="true" />
    {/snippet}
    {#snippet action()}
      {@render toastDismiss()}
    {/snippet}
    {app.notice}
  </Alert>
{/if}
