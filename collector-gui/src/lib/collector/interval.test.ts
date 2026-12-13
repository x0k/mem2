import { describe, expect, it } from "vitest";

import { INTERVAL_PRESETS, humanInterval, isPresetInterval } from "./interval";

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

describe("humanInterval", () => {
  it("lowercases the preset label", () => {
    expect(humanInterval(300)).toBe("every 5 minutes");
    expect(humanInterval(86400)).toBe("every day");
  });

  it("falls back to raw seconds off-preset", () => {
    expect(humanInterval(42)).toBe("every 42 seconds");
    expect(humanInterval(1)).toBe("every 1 second");
  });
});
