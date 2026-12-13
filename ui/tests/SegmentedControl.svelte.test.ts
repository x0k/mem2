import { describe, expect, test, vi } from "vitest";
import { render } from "vitest-browser-svelte";
import { userEvent } from "vitest/browser";

import SegmentedControl from "../src/lib/SegmentedControl.svelte";

const options = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

describe("SegmentedControl", () => {
  test("renders a radiogroup with roving tabindex on the checked option", async () => {
    const screen = await render(SegmentedControl, {
      options,
      value: "light",
      ariaLabel: "Theme",
    });

    await expect.element(screen.getByRole("radiogroup", { name: "Theme" })).toBeInTheDocument();
    await expect
      .element(screen.getByRole("radio", { name: "Light" }))
      .toHaveAttribute("aria-checked", "true");
    await expect
      .element(screen.getByRole("radio", { name: "Light" }))
      .toHaveAttribute("tabindex", "0");
    await expect
      .element(screen.getByRole("radio", { name: "System" }))
      .toHaveAttribute("aria-checked", "false");
    await expect
      .element(screen.getByRole("radio", { name: "System" }))
      .toHaveAttribute("tabindex", "-1");
  });

  test("clicking an option selects it and fires onchange once", async () => {
    const onchange = vi.fn();
    const screen = await render(SegmentedControl, {
      options,
      value: "system",
      ariaLabel: "Theme",
      onchange,
    });

    await screen.getByRole("radio", { name: "Dark" }).click();

    expect(onchange).toHaveBeenCalledTimes(1);
    expect(onchange).toHaveBeenCalledWith("dark");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("aria-checked", "true");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("tabindex", "0");
  });

  test("re-clicking the checked option is a no-op", async () => {
    const onchange = vi.fn();
    const screen = await render(SegmentedControl, {
      options,
      value: "system",
      ariaLabel: "Theme",
      onchange,
    });

    await screen.getByRole("radio", { name: "System" }).click();

    expect(onchange).not.toHaveBeenCalled();
  });

  test("arrow keys move selection and focus, wrapping at the ends", async () => {
    const screen = await render(SegmentedControl, {
      options,
      value: "dark",
      ariaLabel: "Theme",
    });

    const dark = screen.getByRole("radio", { name: "Dark" });
    // Clicking the checked option only focuses it (re-selection is a no-op).
    await dark.click();
    expect(await dark.element()).toBe(document.activeElement);

    await userEvent.keyboard("{ArrowRight}");
    await expect
      .element(screen.getByRole("radio", { name: "System" }))
      .toHaveAttribute("aria-checked", "true");
    expect(await screen.getByRole("radio", { name: "System" }).element()).toBe(
      document.activeElement,
    );

    await userEvent.keyboard("{ArrowLeft}");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("aria-checked", "true");
  });

  test("Home and End jump to the first and last options", async () => {
    const screen = await render(SegmentedControl, {
      options,
      value: "light",
      ariaLabel: "Theme",
    });

    await screen.getByRole("radio", { name: "Light" }).click();
    await userEvent.keyboard("{End}");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("aria-checked", "true");

    await userEvent.keyboard("{Home}");
    await expect
      .element(screen.getByRole("radio", { name: "System" }))
      .toHaveAttribute("aria-checked", "true");
  });

  test("disabled options are skipped by keyboard and leave the tab order", async () => {
    const screen = await render(SegmentedControl, {
      options: [
        { value: "system", label: "System" },
        { value: "light", label: "Light", disabled: true },
        { value: "dark", label: "Dark" },
      ],
      value: "system",
      ariaLabel: "Theme",
    });

    const light = screen.getByRole("radio", { name: "Light" });
    await expect.element(light).toBeDisabled();
    await expect.element(light).toHaveAttribute("tabindex", "-1");

    await screen.getByRole("radio", { name: "System" }).click();
    await userEvent.keyboard("{ArrowRight}");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("aria-checked", "true");
  });

  test("with no checked value the first enabled option is tabbable", async () => {
    const screen = await render(SegmentedControl, {
      options: [
        { value: "system", label: "System", disabled: true },
        { value: "light", label: "Light" },
        { value: "dark", label: "Dark" },
      ],
      ariaLabel: "Theme",
    });

    await expect
      .element(screen.getByRole("radio", { name: "Light" }))
      .toHaveAttribute("tabindex", "0");
    await expect
      .element(screen.getByRole("radio", { name: "Dark" }))
      .toHaveAttribute("tabindex", "-1");
    await expect
      .element(screen.getByRole("radio", { name: "Light" }))
      .toHaveAttribute("aria-checked", "false");
  });
});
