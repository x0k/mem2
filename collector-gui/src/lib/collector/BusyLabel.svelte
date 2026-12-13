<script lang="ts">
  import { Spinner } from "mem2-ui";

  import { getApp } from "#lib/store.svelte";

  const app = getApp();
</script>

{#if app.busy}
  <span class="text-muted flex items-center gap-1.5 text-sm">
    <Spinner />
    {app.busy}…
  </span>
{/if}
