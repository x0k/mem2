<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Panel } from "mem2-ui";
</script>

<div class="mx-auto w-full max-w-xl p-6">
  <Panel title={page.status === 404 ? "Not found" : "Something went wrong"}>
    <p class="text-muted text-sm">{page.error?.message ?? "This page could not be loaded."}</p>
    <p class="mt-3 text-sm"><a href={resolve("/")}>Back to mem2</a></p>
  </Panel>
</div>
