<script lang="ts">
  import { api } from "#lib/api.ts";
  import SearchPanel from "#lib/components/SearchPanel.svelte";
  import { createQuery } from "#lib/task.svelte.ts";
  import type { TagCount } from "#lib/types.ts";

  const tagsQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ tags: TagCount[] }>("/tags", { signal }),
    initialValue: { tags: [] as TagCount[] },
    deps: (): [] => [],
  });

  let tags = $derived(tagsQuery.current.tags);
</script>

<SearchPanel {tags} />
