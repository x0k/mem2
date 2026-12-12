<script lang="ts" generics="V extends string">
  import type { Snippet } from "svelte";

  import { firstEnabledIndex, lastEnabledIndex, nextEnabledIndex } from "./rovingTabindex";
  import type { UiIcon } from "./types";

  // Labelled tab strip (APG tabs pattern, automatic activation): a
  // `tablist` row whose selected tab is the only tabbable stop (roving
  // tabindex); ArrowLeft/ArrowRight move selection and focus with
  // wrap-around, Home/End jump to the ends. `value` is bindable
  // (plainly, or as a function binding when the backing state drives a
  // URL), so parents can keep the selection in sync however they like.
  // Panels: pass a `children` snippet and Tabs renders the active
  // `tabpanel` itself (`${id}-panel-${value}`, labelled by the tab);
  // omit it and the parent renders its own panels following the same
  // id convention. `id` defaults to a unique `$props.id()`, so parents
  // only pass one when their panels (or other markup) reference it.
  interface Option {
    value: V;
    label: string;
    icon?: UiIcon;
  }

  interface Props {
    value: V;
    options: readonly Option[];
    ariaLabel: string;
    id?: string;
    children?: Snippet<[V]>;
  }

  const generatedId = $props.id();

  let { value = $bindable(), options, ariaLabel, id = generatedId, children }: Props = $props();

  // Tab buttons by option index, so arrow navigation can move focus to
  // the newly selected tab.
  let buttonEls = $state<Array<HTMLButtonElement | undefined>>([]);

  // Roving tabindex target: the selected tab, or the first tab when the
  // current value matches no option.
  const tabbableIndex = $derived.by(() => {
    const selected = options.findIndex((option) => option.value === value);
    return selected >= 0 ? selected : 0;
  });

  function activate(index: number): void {
    const option = options[index];
    if (!option || option.value === value) return;
    value = option.value;
  }

  function activateAndFocus(index: number): void {
    activate(index);
    buttonEls[index]?.focus();
  }

  function handleKeydown(event: KeyboardEvent, index: number): void {
    let targetIndex: number;
    switch (event.key) {
      case "ArrowRight":
        targetIndex = nextEnabledIndex(options.length, index, 1, () => false);
        break;
      case "ArrowLeft":
        targetIndex = nextEnabledIndex(options.length, index, -1, () => false);
        break;
      case "Home":
        targetIndex = firstEnabledIndex(options.length, () => false);
        break;
      case "End":
        targetIndex = lastEnabledIndex(options.length, () => false);
        break;
      default:
        return;
    }
    if (targetIndex < 0 || targetIndex >= options.length) return;
    event.preventDefault();
    activateAndFocus(targetIndex);
  }
</script>

<div role="tablist" aria-label={ariaLabel} class="border-line flex flex-wrap gap-1 border-b">
  {#each options as option, index (option.value)}
    {const Icon = $derived(option.icon)}
    <button
      type="button"
      role="tab"
      id={`${id}-tab-${option.value}`}
      aria-selected={value === option.value}
      aria-controls={`${id}-panel-${option.value}`}
      tabindex={index === tabbableIndex ? 0 : -1}
      onclick={() => activateAndFocus(index)}
      onkeydown={(event) => handleKeydown(event, index)}
      bind:this={buttonEls[index]}
      class={[
        "-mb-px inline-flex cursor-pointer items-center gap-1.5 border-b-2 px-3 py-2 text-sm transition-colors",
        value === option.value
          ? "border-accent text-ink font-medium"
          : "text-muted hover:text-ink border-transparent",
      ]}
    >
      {#if Icon}
        <Icon class="size-4 shrink-0" aria-hidden="true" />
      {/if}
      {option.label}
    </button>
  {/each}
</div>

{#if children}
  <div
    role="tabpanel"
    id={`${id}-panel-${value}`}
    aria-labelledby={`${id}-tab-${value}`}
    tabindex="0"
    class="flex min-h-0 flex-1 flex-col"
  >
    {@render children(value)}
  </div>
{/if}
