import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";

import Switch from "../src/lib/Switch.svelte";

describe("Switch", () => {
  test("renders its title and description with an unchecked box", async () => {
    const screen = await render(Switch, {
      title: "Enable sync",
      description: "Upload captures automatically",
    });

    await expect.element(screen.getByText("Enable sync")).toBeInTheDocument();
    await expect.element(screen.getByText("Upload captures automatically")).toBeInTheDocument();
    const box = screen.getByRole("checkbox", { name: /enable sync/i });
    await expect.element(box).toBeInTheDocument();
    expect((await box.element()) as HTMLInputElement).toMatchObject({ checked: false });
  });

  test("toggling fires onchange with the new checked state", async () => {
    const onchange = vi.fn();
    const screen = await render(Switch, { title: "Enable sync", onchange });
    const box = screen.getByRole("checkbox", { name: /enable sync/i });

    await box.click();
    expect(onchange).toHaveBeenCalledWith(true);
    expect((await box.element()) as HTMLInputElement).toMatchObject({ checked: true });

    await box.click();
    expect(onchange).toHaveBeenLastCalledWith(false);
  });

  test("a checked switch starts checked", async () => {
    const screen = await render(Switch, { title: "Enable sync", checked: true });
    const box = screen.getByRole("checkbox", { name: /enable sync/i });

    expect((await box.element()) as HTMLInputElement).toMatchObject({ checked: true });
  });

  test("disabled switch cannot be toggled", async () => {
    const onchange = vi.fn();
    const screen = await render(Switch, {
      title: "Enable sync",
      disabled: true,
      onchange,
    });
    const box = screen.getByRole("checkbox", { name: /enable sync/i });

    await expect.element(box).toBeDisabled();
    expect(onchange).not.toHaveBeenCalled();
  });
});
