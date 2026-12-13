import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";

import RemoveButton from "./RemoveButton.svelte";

describe("RemoveButton", () => {
  test("renders the given label and fires onclick", async () => {
    const onclick = vi.fn();
    const screen = await render(RemoveButton, { label: "Remove", onclick });
    const button = screen.getByRole("button", { name: "Remove" });

    await expect.element(button).toBeInTheDocument();
    await button.click();
    expect(onclick).toHaveBeenCalledTimes(1);
  });

  test("passes rest attributes such as disabled through to the button", async () => {
    const screen = await render(RemoveButton, {
      label: "Remove",
      disabled: true,
      "aria-label": "Remove document",
    });

    await expect.element(screen.getByRole("button", { name: "Remove document" })).toBeDisabled();
  });
});
