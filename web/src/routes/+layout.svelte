<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { ConfirmDialog, LanguageToggle, ThemeToggle } from "mem2-ui";
  import { localeManager } from "mem2-ui/locale.svelte.js";
  import { themeManager } from "mem2-ui/theme.svelte.js";

  import { localeAdapter } from "#lib/locale.ts";
  import { m } from "#lib/paraglide/messages.js";
  import { themeAdapter } from "#lib/theme.ts";

  import "../app.css";

  // The inline script in app.html already stamped data-theme, so this only
  // syncs the manager's state and starts persistence.
  void themeManager.init(themeAdapter);
  void localeManager.init(localeAdapter);

  let { children } = $props();
  let current = $derived(page.url.pathname);

  // The instance title is injected into the shell by the Rust server. In `dev`
  // the placeholder survives, so fall back to the default name.
  const DEFAULT_TITLE = "mem2";
  const TITLE_PLACEHOLDER = "__MEM2_TITLE__";

  function instanceTitle(): string {
    if (typeof document === "undefined") return DEFAULT_TITLE;
    const value = document
      .querySelector('meta[name="mem2-title"]')
      ?.getAttribute("content")
      ?.trim();
    return value && value !== TITLE_PLACEHOLDER ? value : DEFAULT_TITLE;
  }

  const title = instanceTitle();

  $effect(() => {
    document.title = m.layout_title({ title });
  });

  const links = [
    { href: "/", label: m.nav_search() },
    { href: "/capture", label: m.nav_capture() },
    { href: "/retention", label: m.nav_retention() },
    { href: "/account", label: m.nav_settings() },
  ] as const;

  function isActive(href: string): boolean {
    if (href === "/") return current === "/";
    return current === href || current.startsWith(`${href}/`);
  }
</script>

<a
  href="#main"
  class="focus:bg-panel sr-only focus:not-sr-only focus:absolute focus:top-4 focus:left-4 focus:z-50 focus:rounded-md focus:px-3 focus:py-2"
>
  {m.layout_skip_to_content()}
</a>

<div class="shell mx-auto min-h-screen px-4 pt-6 pb-20 sm:px-6">
  <header class="mb-6 flex flex-wrap items-center justify-between gap-3">
    <a href={resolve("/")} class="text-ink flex items-center gap-2.5 hover:no-underline">
      <span
        aria-hidden="true"
        class="border-line bg-panel grid size-10 place-items-center rounded-[10px] border font-mono text-[17px] font-bold"
      >
        m2
      </span>
      <span class="text-xl font-semibold tracking-tight">{title}</span>
    </a>
    <div class="flex flex-wrap items-center gap-2">
      <nav aria-label={m.nav_main_label()} class="flex flex-wrap gap-1">
        {#each links as link (link.href)}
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
      <LanguageToggle />
      <ThemeToggle />
    </div>
  </header>

  <main id="main" class="space-y-4">
    {@render children()}
  </main>
</div>

<ConfirmDialog
  defaultTitle={m.confirm_default_title()}
  defaultConfirmLabel={m.confirm_default_label()}
  defaultCancelLabel={m.confirm_default_cancel()}
/>
