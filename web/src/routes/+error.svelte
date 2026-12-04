<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";

  import Panel from "#lib/components/Panel.svelte";
</script>

<Panel>
  <h1 class="text-lg font-semibold">
    {page.status === 404 ? "Not found" : "Something went wrong"}
  </h1>
  <p class="text-muted mt-2 text-sm">
    {page.error?.message ?? "The page could not be loaded."}
  </p>
  <p class="mt-3 text-sm"><a href={resolve("/")}>Back to search</a></p>
</Panel>
