import { describe, expect, it } from "vitest";

import { plainCheckLabel } from "./checks";

describe("plainCheckLabel", () => {
  it("maps backend labels to plain language", () => {
    expect(plainCheckLabel("mem2 server http://127.0.0.1:8799")).toBe("Your mem2 server");
    expect(plainCheckLabel("config")).toBe("Settings file");
    expect(plainCheckLabel("stt api")).toBe("Speech-to-text service");
    expect(plainCheckLabel("token env MEM2_API_KEY")).toBe("Sign-in key");
  });

  it("rewrites per-source prefixes keeping the source name", () => {
    expect(plainCheckLabel("feed hn")).toBe("News feed hn");
    expect(plainCheckLabel("imap INBOX")).toBe("Email inbox INBOX");
    expect(plainCheckLabel("youtube api UC123")).toBe("YouTube channel UC123");
  });

  it("passes unknown labels through and is case-insensitive", () => {
    expect(plainCheckLabel("build HTTP client")).toBe("build HTTP client");
    expect(plainCheckLabel("MEM2 SERVER x")).toBe("Your mem2 server");
  });
});
