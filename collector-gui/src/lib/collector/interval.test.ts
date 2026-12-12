import { describe, expect, it } from "vitest";

import { INTERVAL_PRESETS, isPresetInterval } from "./interval";

describe("isPresetInterval", () => {
  it("matches shipped presets", () => {
    for (const preset of INTERVAL_PRESETS) {
      expect(isPresetInterval(preset.value)).toBe(true);
    }
  });

  it("rejects non-presets and non-numbers", () => {
    expect(isPresetInterval(301)).toBe(false);
    expect(isPresetInterval(0)).toBe(false);
    expect(isPresetInterval(null)).toBe(false);
    expect(isPresetInterval(undefined)).toBe(false);
    expect(isPresetInterval("300" as unknown as number)).toBe(false);
  });
});
