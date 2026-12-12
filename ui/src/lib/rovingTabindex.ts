// Roving-tabindex index math shared by Tabs and SegmentedControl:
// arrow/Home/End navigation over options, skipping disabled ones.
// Pure index arithmetic — focus/DOM glue stays in each component.

/** Next enabled index from `from` in `direction`, wrapping around; -1 when none. */
export function nextEnabledIndex(
  length: number,
  from: number,
  direction: 1 | -1,
  isDisabled: (index: number) => boolean,
): number {
  for (let step = 1; step <= length; step += 1) {
    const candidate = (from + step * direction + length) % length;
    if (!isDisabled(candidate)) return candidate;
  }
  return -1;
}

/** First enabled index, or -1 when every option is disabled (or there are none). */
export function firstEnabledIndex(length: number, isDisabled: (index: number) => boolean): number {
  for (let index = 0; index < length; index += 1) {
    if (!isDisabled(index)) return index;
  }
  return -1;
}

/** Last enabled index, or -1 when every option is disabled (or there are none). */
export function lastEnabledIndex(length: number, isDisabled: (index: number) => boolean): number {
  for (let index = length - 1; index >= 0; index -= 1) {
    if (!isDisabled(index)) return index;
  }
  return -1;
}
