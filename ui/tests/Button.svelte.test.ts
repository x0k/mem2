import { createRawSnippet } from "svelte";
import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";

import Button from "../src/lib/Button.svelte";

const label = () => createRawSnippet(() => ({ render: () => "<span>Save changes</span>" }));

describe("Button", () => {
  test("renders as a button of type button by default and fires onclick", async () => {
    const onclick = vi.fn();
    const screen = await render(Button, { children: label(), onclick });
    const button = screen.getByRole("button", { name: "Save changes" });

    await expect.element(button).toBeInTheDocument();
    await expect.element(button).toHaveAttribute("type", "button");

    await button.click();
    expect(onclick).toHaveBeenCalledTimes(1);
  });

  test("passes through type=submit and rest attributes", async () => {
    const screen = await render(Button, {
      children: label(),
      type: "submit",
      "aria-label": "Save document",
      disabled: true,
    });
    const button = screen.getByRole("button", { name: "Save document" });

    await expect.element(button).toHaveAttribute("type", "submit");
    await expect.element(button).toBeDisabled();
  });
});
