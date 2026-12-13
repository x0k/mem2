import { describe, expect, test } from "vitest";
import { render } from "vitest-browser-svelte";

import CheckResultsList from "./CheckResultsList.svelte";

describe("CheckResultsList", () => {
  test("renders nothing when there are no results", async () => {
    const screen = await render(CheckResultsList, { results: [] });

    await expect.element(screen.getByRole("list")).not.toBeInTheDocument();
  });

  test("renders each result with its status badge and message", async () => {
    const screen = await render(CheckResultsList, {
      results: [
        { label: "mem2 server", ok: true, message: "http://127.0.0.1:8799" },
        { label: "config file", ok: false, message: "not found" },
      ],
    });

    await expect.element(screen.getByRole("list")).toBeInTheDocument();
    await expect.element(screen.getByText("Works")).toBeInTheDocument();
    await expect.element(screen.getByText("Problem")).toBeInTheDocument();
    await expect.element(screen.getByText("http://127.0.0.1:8799")).toBeInTheDocument();
    await expect.element(screen.getByText("not found")).toBeInTheDocument();
  });
});
