<script lang="ts">
  import { parseDocumentBody, type BodyRow, type Segment } from "../documentBody";
  import Highlight from "./Highlight.svelte";

  interface Props {
    body: string;
    url?: string | null;
    sourceType?: string;
    highlightQuery?: string;
  }

  let { body, url = null, sourceType = "", highlightQuery = "" }: Props = $props();

  let blocks = $derived(parseDocumentBody(body, url, sourceType));

  const linkClass =
    "text-accent decoration-accent/40 break-all underline-offset-2 hover:decoration-accent";
  const timeClass =
    "text-accent shrink-0 pt-1 font-mono text-xs underline-offset-2 hover:underline";
  const captionTimeClass = "text-muted hover:text-accent mr-1 align-baseline font-mono text-[11px]";
</script>

{#snippet inline(segments: Segment[])}
  {#each segments as segment, index (index)}
    {#if segment.href}
      <a href={segment.href} rel="external noreferrer noopener" target="_blank" class={linkClass}
        ><Highlight text={segment.text} query={highlightQuery} /></a
      >
    {:else}
      <Highlight text={segment.text} query={highlightQuery} />
    {/if}
  {/each}
{/snippet}

{#snippet row(row: BodyRow)}
  <li class="flex gap-3">
    {#if row.href}
      <a href={row.href} rel="external noreferrer noopener" target="_blank" class={timeClass}>
        {row.label}
      </a>
    {:else}
      <span class="text-muted shrink-0 pt-1 font-mono text-xs">{row.label}</span>
    {/if}
    <span class="min-w-0 flex-1">{@render inline(row.segments)}</span>
  </li>
{/snippet}

<div class="text-sm leading-7 break-words">
  {#each blocks as block, index (index)}
    {#if block.kind === "heading"}
      <h3 class="mt-6 mb-1 text-sm font-semibold first:mt-0">
        <Highlight text={block.text} query={highlightQuery} />
      </h3>
    {:else if block.kind === "paragraph"}
      <p class="mt-3 first:mt-0">{@render inline(block.segments)}</p>
    {:else if block.kind === "chapters"}
      <div class="mt-4 first:mt-0">
        {#if block.lead}
          <p class="text-muted mb-2 text-xs font-medium tracking-wide uppercase">
            {@render inline(block.lead)}
          </p>
        {/if}
        <ul class="space-y-1">
          {#each block.rows as entry, rowIndex (rowIndex)}
            {@render row(entry)}
          {/each}
        </ul>
      </div>
    {:else if block.kind === "transcript"}
      <div class="mt-5 space-y-5 first:mt-0">
        {#each block.paragraphs as paragraph, paragraphIndex (paragraphIndex)}
          <p>
            {#each paragraph.captions as caption, captionIndex (captionIndex)}
              {#if caption.href}
                <a
                  href={caption.href}
                  rel="external noreferrer noopener"
                  target="_blank"
                  class={captionTimeClass}>{caption.label}</a
                >
              {:else}
                <span class={captionTimeClass}>{caption.label}</span>
              {/if}
              {@render inline(caption.segments)}
            {/each}
          </p>
        {/each}
      </div>
    {/if}
  {/each}
</div>
