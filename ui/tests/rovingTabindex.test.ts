import { describe, expect, it } from "vitest";

import { firstEnabledIndex, lastEnabledIndex, nextEnabledIndex } from "../src/lib/rovingTabindex";

const noneDisabled = () => false;
const disabledAt =
  (...indexes: number[]) =>
  (index: number) =>
    indexes.includes(index);

describe("nextEnabledIndex", () => {
  it("steps forward and wraps around the end", () => {
    expect(nextEnabledIndex(3, 0, 1, noneDisabled)).toBe(1);
    expect(nextEnabledIndex(3, 2, 1, noneDisabled)).toBe(0);
  });

  it("steps backward and wraps around the start", () => {
    expect(nextEnabledIndex(3, 2, -1, noneDisabled)).toBe(1);
    expect(nextEnabledIndex(3, 0, -1, noneDisabled)).toBe(2);
  });

  it("skips disabled options in both directions", () => {
    const isDisabled = disabledAt(1);
    expect(nextEnabledIndex(3, 0, 1, isDisabled)).toBe(2);
    expect(nextEnabledIndex(3, 2, -1, isDisabled)).toBe(0);
  });

  it("returns -1 when every option is disabled or there are none", () => {
    expect(nextEnabledIndex(2, 0, 1, disabledAt(0, 1))).toBe(-1);
    expect(nextEnabledIndex(0, 0, 1, noneDisabled)).toBe(-1);
  });
});

describe("first/lastEnabledIndex", () => {
  it("finds the first and last enabled options", () => {
    const isDisabled = disabledAt(0, 3);
    expect(firstEnabledIndex(4, isDisabled)).toBe(1);
    expect(lastEnabledIndex(4, isDisabled)).toBe(2);
  });

  it("returns -1 when nothing is enabled", () => {
    expect(firstEnabledIndex(2, disabledAt(0, 1))).toBe(-1);
    expect(lastEnabledIndex(0, noneDisabled)).toBe(-1);
  });
});
