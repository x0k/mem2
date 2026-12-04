<script lang="ts">
  import { api } from "#lib/api.ts";
  import CapturePanel from "#lib/components/CapturePanel.svelte";
  import DiscoverPanel from "#lib/components/DiscoverPanel.svelte";
  import SearchPanel from "#lib/components/SearchPanel.svelte";
  import { createQuery } from "#lib/task.svelte.ts";
  import type { TagCount } from "#lib/types.ts";

  const tagsQuery = createQuery({
    execute: (signal: AbortSignal) => api<{ tags: TagCount[] }>("/tags", { signal }),
    initialValue: { tags: [] as TagCount[] },
    deps: (): [] => [],
  });

  let tags = $derived(tagsQuery.current.tags);

  function refreshTags(): void {
    tagsQuery.run();
  }
</script>

<div class="space-y-5">
  <SearchPanel {tags} />
  <CapturePanel onCaptured={refreshTags} />
  <DiscoverPanel onCaptured={refreshTags} />
</div>
