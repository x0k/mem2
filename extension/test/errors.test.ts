import { describe, expect, it } from "vitest";

import { errorText } from "../src/errors";

describe("errorText", () => {
  it("prefers an Error's message", () => {
    expect(errorText(new Error("boom"))).toBe("boom");
  });

  it("falls back to String(error) for an empty message", () => {
    expect(errorText(new Error(""))).toBe("Error");
  });

  it("reads a plain object's message property", () => {
    expect(errorText({ message: "plain" })).toBe("plain");
    expect(errorText({ message: 42 })).toBe("42");
  });

  it("stringifies primitives and empty-message objects", () => {
    expect(errorText("oops")).toBe("oops");
    expect(errorText(0)).toBe("0");
    expect(errorText({ message: "" })).toBe("[object Object]");
  });

  it("does not throw on nullish errors (the old inline idiom did)", () => {
    expect(errorText(null)).toBe("null");
    expect(errorText(undefined)).toBe("undefined");
  });
});
