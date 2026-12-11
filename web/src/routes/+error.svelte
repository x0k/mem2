<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Panel } from "mem2-ui";

  import { m } from "#lib/paraglide/messages.js";
</script>

<Panel>
  <h1 class="text-lg font-semibold">
    {page.status === 404 ? m.error_not_found() : m.error_generic()}
  </h1>
  <p class="text-muted mt-2 text-sm">
    {page.error?.message ?? m.error_page_could_not_be_loaded()}
  </p>
  <p class="mt-3 text-sm"><a href={resolve("/")}>{m.error_back_to_search()}</a></p>
</Panel>
