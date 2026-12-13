<script lang="ts">
  import { Badge } from "mem2-ui";

  import { plainCheckLabel } from "#lib/collector/checks";
  import { m } from "#lib/paraglide/messages.js";
  import type { CheckResult } from "#lib/tauri";

  let { results }: { results: CheckResult[] } = $props();
</script>

{#if results.length > 0}
  <ul class="space-y-2">
    {#each results as result (result.label)}
      <li class="flex flex-wrap items-center gap-2">
        <span class="font-medium">{plainCheckLabel(result.label)}</span>
        <Badge variant={result.ok ? "accent" : "error"}
          >{result.ok ? m.checks_works() : m.checks_problem()}</Badge
        >
        <span class="text-muted text-sm break-all">{result.message}</span>
      </li>
    {/each}
  </ul>
{/if}
