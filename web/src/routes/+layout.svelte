<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";

  import ConfirmDialog from "#lib/ConfirmDialog.svelte";

  import "../app.css";

  let { children } = $props();
  let current = $derived(page.url.pathname);

  // The header title. Kept in one place so it can become an instance setting
  // without touching the markup.
  const title = "Second memory";

  const links = [
    { href: "/", label: "Search" },
    { href: "/capture", label: "Capture" },
    { href: "/discover", label: "Discover" },
    { href: "/topics", label: "Topics" },
    { href: "/labels", label: "Tags" },
    { href: "/retention", label: "Retention" },
    { href: "/account", label: "Settings" },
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
  Skip to content
</a>

<div class="mx-auto min-h-screen w-full max-w-5xl px-4 pt-6 pb-20 sm:px-6">
  <header class="mb-6 flex flex-wrap items-center justify-between gap-3">
    <a href={resolve("/")} class="text-ink flex items-center gap-2.5 hover:no-underline">
      <span
        aria-hidden="true"
        class="border-line bg-panel grid size-10 place-items-center rounded-[10px] border font-mono text-[17px] font-bold"
      >
        m2
      </span>
      <span class="text-lg font-semibold tracking-tight">{title}</span>
    </a>
    <nav aria-label="Main" class="flex flex-wrap gap-1">
      {#each links as link (link.href)}
        <a
          href={resolve(link.href)}
          aria-current={isActive(link.href) ? "page" : undefined}
          class={[
            "rounded-md px-2.5 py-1 text-sm transition-colors",
            isActive(link.href) ? "bg-panel text-ink" : "text-muted hover:bg-panel hover:text-ink",
          ].join(" ")}
        >
          {link.label}
        </a>
      {/each}
    </nav>
  </header>

  <main id="main" class="space-y-4">
    {@render children()}
  </main>
</div>

<ConfirmDialog />
