<script lang="ts">
  import type { Snippet } from "svelte";

  import type { UiIcon } from "../icons";

  let {
    icon: Icon,
    title,
    split = false,
    children,
    actions,
  }: {
    icon: UiIcon;
    title: string;
    split?: boolean;
    children: Snippet;
    actions?: Snippet;
  } = $props();
</script>

<div class="panel-head" class:split>
  <div class="panel-head-copy">
    <h1><Icon class="heading-icon" /> {title}</h1>
    <p class="meta">{@render children()}</p>
  </div>
  {#if actions}
    <div class="actions panel-actions">{@render actions()}</div>
  {/if}
</div>

<style>
  .panel-head h1 {
    display: flex;
    align-items: center;
    gap: 9px;
    margin: 0 0 6px;
    font-size: 24px;
    line-height: 1.2;
  }

  /* Icons are passed as a class to the generated SVG components, so the rule
     must be global; a scoped selector would never match outside this template. */
  :global(.heading-icon) {
    flex: none;
    width: 22px;
    height: 22px;
    color: var(--accent);
  }

  .panel-head-copy {
    flex: 1;
    min-width: 0;
  }

  .panel-head p {
    margin: 0;
    line-height: 1.5;
  }

  .split {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    flex-wrap: wrap;
  }

  .panel-actions {
    flex: none;
    margin-top: 8px;
  }

  @media (max-width: 820px) {
    .panel-head h1 {
      font-size: 21px;
    }
  }
</style>
