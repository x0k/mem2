<script lang="ts">
  import { resolve } from "$app/paths";
  import { page } from "$app/state";
  import { Panel } from "mem2-ui";

  import { m } from "#lib/paraglide/messages.js";
</script>

<div class="mx-auto w-full max-w-xl p-6">
  <Panel title={page.status === 404 ? m.error_not_found() : m.error_generic()}>
    <p class="text-muted text-sm">{page.error?.message ?? m.error_page_could_not_be_loaded()}</p>
    <p class="mt-3 text-sm"><a href={resolve("/")}>{m.error_back_to_mem2()}</a></p>
  </Panel>
</div>
