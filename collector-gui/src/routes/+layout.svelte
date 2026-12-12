<script lang="ts">
  import { goto } from "$app/navigation";
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { Button, Toast } from "mem2-ui";
  import Settings from "~icons/lucide/settings";

  import "../app.css";
  import ConnectionSetupDialog from "../lib/ConnectionSetupDialog.svelte";
  import SettingsDialog from "../lib/SettingsDialog.svelte";
  import { createAppStore, setApp } from "../lib/store.svelte";

  const app = setApp(createAppStore());

  const NAV_LINKS = [
    { href: "/", label: "Search" },
    { href: "/capture", label: "Capture" },
    { href: "/collector", label: "Collect" },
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
    const timer = setTimeout(() => app.dismissNotice(), 5000);
    return () => clearTimeout(timer);
  });

  // Global file drop: queue the dropped paths for the Capture page (which
  // consumes them) and go there. Guarded so browser-mock dev, with no
  // Tauri webview, simply has no native drop support.
  $effect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    try {
      getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "drop" && event.payload.paths.length > 0) {
            app.queueCaptureDrop(event.payload.paths);
            void goto(resolve("/capture"));
          }
        })
        .then((fn) => {
          if (cancelled) fn();
          else unlisten = fn;
        })
        .catch(() => {
          // Drag-and-drop is unavailable in this environment.
        });
    } catch {
      // Drag-and-drop is unavailable in this environment.
    }
    return () => {
      cancelled = true;
      unlisten?.();
    };
  });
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
  Skip to content
</a>

<div class="shell mx-auto flex h-dvh flex-col px-4 pt-6 pb-6 sm:px-6">
  <header class="mb-6 flex flex-wrap items-center justify-between gap-3">
    <a href={resolve("/")} class="text-ink flex items-center gap-2.5 hover:no-underline">
      <span
        aria-hidden="true"
        class="border-line bg-panel grid size-10 place-items-center rounded-[10px] border font-mono text-[17px] font-bold"
      >
        m2
      </span>
      <span class="text-xl font-semibold tracking-tight">mem2</span>
    </a>

    <div class="flex flex-wrap items-center gap-2">
      <nav aria-label="Main" class="flex flex-wrap gap-1">
        {#each NAV_LINKS as link (link.href)}
          <a
            href={resolve(link.href)}
            aria-current={isActive(link.href) ? "page" : undefined}
            class={[
              "rounded-md px-2.5 py-1 text-sm transition-colors",
              isActive(link.href)
                ? "bg-panel text-ink"
                : "text-muted hover:bg-panel hover:text-ink",
            ]}
          >
            {link.label}
          </a>
        {/each}
      </nav>

      <Button
        variant="ghost"
        size="sm"
        aria-label="Settings"
        title="Settings"
        onclick={() => app.openSettings()}
        ><Settings class="size-4 shrink-0" aria-hidden="true" /></Button
      >
    </div>
  </header>

  <main id="main" class="relative flex min-h-0 flex-1 flex-col overflow-y-auto">
    {@render children()}
  </main>
</div>

<ConnectionSetupDialog />
<SettingsDialog />
{#if app.error}
  <Toast text={app.error} kind="err" ondismiss={() => app.dismissError()} />
{/if}
{#if app.notice}
  <Toast text={app.notice} kind="ok" ondismiss={() => app.dismissNotice()} />
{/if}
