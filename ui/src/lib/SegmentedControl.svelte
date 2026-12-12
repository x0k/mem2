<script lang="ts" generics="V extends string">
  import type { ClassValue } from "svelte/elements";

  import type { UiIcon } from "./types";

  // Shared segmented / radiogroup control behind ThemeToggle,
  // LanguageToggle and the other pill/joined/compact option groups in the
  // host apps. `value` is bindable, so pure-state parents can use
  // `bind:value` — plainly for a variable, or as a function binding
  // (`bind:value={get, set}`) when the backing store isn't a plain variable
  // (e.g. manager state whose setter also persists). `onchange` still
  // fires (after the bound value is updated) for side effects such as
  // persistence, which remains the caller's job. Parents that pass
  // `value` + `onchange` without binding keep working: the internal
  // assignment is then an optimistic local copy that the parent's next
  // `value` overrides. Keyboard support follows the
  // radiogroup pattern: a roving tabindex keeps only the checked option
  // (or the first enabled one when nothing is checked) in the tab order,
  // while arrows (wrapping, skipping disabled) and Home/End both move
  // focus and select. The `field` variant matches `.field` height (42px,
  // measured: h-9 buttons at 36px + p-0.5 container padding 4px + border
  // 2px — `.field` controls render 42px in practice, not the assumed
  // 38px) for form rows beside field inputs/selects; `pill` stays the
  // compact header-toggle sizing.
  interface Option {
    value: V;
    label?: string;
    icon?: UiIcon;
    iconOnly?: boolean;
    ariaLabel?: string;
    title?: string;
    disabled?: boolean;
  }

  interface Props {
    options: readonly Option[];
    value?: V;
    onchange?: (value: V) => void;
    ariaLabel: string;
    variant?: "pill" | "joined" | "compact" | "field";
    disabled?: boolean;
    class?: ClassValue;
  }

  let {
    options,
    value = $bindable(),
    onchange,
    ariaLabel,
    variant = "pill",
    disabled = false,
    class: extra = "",
  }: Props = $props();

  const variants: Record<
    NonNullable<Props["variant"]>,
    { container: string; button: string; active: string; inactive: string; icon: string }
  > = {
    pill: {
      container: "border-line bg-panel inline-flex items-center gap-0.5 rounded-md border p-0.5",
      button:
        "grid h-7 min-w-7 cursor-pointer place-items-center rounded-[5px] px-1.5 text-[11px] font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50",
      active: "bg-accent-soft text-accent",
      inactive: "text-muted hover:bg-panel-2 hover:text-ink",
      icon: "size-4",
    },
    field: {
      container: "border-line bg-canvas inline-flex items-center gap-0.5 rounded-md border p-0.5",
      button:
        "flex h-9 cursor-pointer items-center justify-center rounded-[5px] px-3 text-sm transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50",
      active: "bg-accent-soft text-accent",
      inactive: "text-muted hover:bg-panel-2 hover:text-ink",
      icon: "size-4",
    },
    joined: {
      container: "flex",
      button:
        "grid w-10 cursor-pointer place-items-center border-y border-r py-2 text-sm transition-colors first:rounded-l-md first:border-l last:rounded-r-md focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50",
      active: "border-line bg-panel-2 text-ink font-semibold",
      inactive: "border-line bg-canvas text-muted hover:text-ink",
      icon: "size-5",
    },
    compact: {
      container:
        "border-line bg-canvas inline-flex items-center gap-0.5 rounded-[7px] border p-0.5",
      button:
        "cursor-pointer rounded-[5px] px-2 py-[3px] text-[10px] leading-[1.4] font-semibold transition-colors focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent disabled:cursor-default disabled:opacity-50",
      active: "bg-accent-soft text-accent",
      inactive: "text-muted hover:text-ink",
      icon: "size-4",
    },
  };

  let buttonEls: Array<HTMLButtonElement | undefined> = [];

  // Collects each button element into `buttonEls` by index (and clears it on
  // teardown) so keyboard navigation can move focus to the selected option.
  function registerButton(index: number) {
    return (element: HTMLButtonElement) => {
      buttonEls[index] = element;
      return () => {
        buttonEls[index] = undefined;
      };
    };
  }

  function optionDisabled(option: Option): boolean {
    return disabled || option.disabled === true;
  }

  // Roving tabindex target: the checked option when it is enabled, otherwise
  // the first enabled option (covers an undefined `value`, and keeps a
  // disabled checked option out of the tab order). -1 when nothing is enabled.
  const tabbableIndex = $derived.by(() => {
    if (disabled) return -1;
    const checkedIndex = options.findIndex(
      (option) => option.value === value && option.disabled !== true,
    );
    if (checkedIndex !== -1) return checkedIndex;
    return options.findIndex((option) => option.disabled !== true);
  });

  // Single selection path for clicks and keys: update the (bindable) value
  // first, then notify `onchange` for side effects. Disabled options and
  // re-selecting the current value are no-ops — no assignment, no onchange.
  function choose(option: Option): void {
    if (optionDisabled(option) || option.value === value) return;
    value = option.value;
    onchange?.(option.value);
  }

  function selectAndFocus(index: number): void {
    const option = options[index];
    if (!option) return;
    choose(option);
    buttonEls[index]?.focus();
  }

  function stepIndex(from: number, direction: 1 | -1): number {
    for (let step = 1; step <= options.length; step += 1) {
      const candidate = (from + step * direction + options.length) % options.length;
      const option = options[candidate];
      if (option && !optionDisabled(option)) return candidate;
    }
    return -1;
  }

  function handleKeydown(event: KeyboardEvent, index: number): void {
    let targetIndex: number;
    switch (event.key) {
      case "ArrowRight":
      case "ArrowDown":
        targetIndex = stepIndex(index, 1);
        break;
      case "ArrowLeft":
      case "ArrowUp":
        targetIndex = stepIndex(index, -1);
        break;
      case "Home":
        targetIndex = options.findIndex((option) => !optionDisabled(option));
        break;
      case "End":
        targetIndex =
          options.length -
          1 -
          [...options].reverse().findIndex((option) => !optionDisabled(option));
        break;
      default:
        return;
    }
    if (targetIndex < 0 || targetIndex >= options.length) return;
    event.preventDefault();
    selectAndFocus(targetIndex);
  }
</script>

<div class={[variants[variant].container, extra]} role="radiogroup" aria-label={ariaLabel}>
  {#each options as option, index (option.value)}
    {@const accessibleName = option.ariaLabel ?? option.label ?? option.title}
    {@const Icon = option.icon}
    <button
      type="button"
      role="radio"
      aria-checked={value === option.value}
      aria-label={accessibleName}
      title={option.title ?? accessibleName}
      tabindex={index === tabbableIndex ? 0 : -1}
      disabled={optionDisabled(option)}
      class={[
        variants[variant].button,
        value === option.value ? variants[variant].active : variants[variant].inactive,
      ]}
      onclick={() => choose(option)}
      onkeydown={(event) => handleKeydown(event, index)}
      {@attach registerButton(index)}
    >
      {#if Icon}
        <Icon class={variants[variant].icon} aria-hidden="true" />
      {/if}
      {#if option.label && !option.iconOnly}
        {option.label}
      {/if}
    </button>
  {/each}
</div>
