import { createRawSnippet } from "svelte";
import { describe, expect, test } from "vitest";
import { render } from "vitest-browser-svelte";
import { userEvent } from "vitest/browser";

import Tabs from "../src/lib/Tabs.svelte";

const options = [
  { value: "alpha", label: "Alpha" },
  { value: "beta", label: "Beta" },
  { value: "gamma", label: "Gamma" },
];

describe("Tabs", () => {
  test("renders a tablist with roving tabindex on the selected tab", async () => {
    const screen = await render(Tabs, {
      options,
      value: "beta",
      ariaLabel: "Sections",
      id: "sections",
    });

    await expect.element(screen.getByRole("tablist", { name: "Sections" })).toBeInTheDocument();
    await expect
      .element(screen.getByRole("tab", { name: "Beta" }))
      .toHaveAttribute("aria-selected", "true");
    await expect
      .element(screen.getByRole("tab", { name: "Beta" }))
      .toHaveAttribute("tabindex", "0");
    await expect
      .element(screen.getByRole("tab", { name: "Alpha" }))
      .toHaveAttribute("aria-selected", "false");
    await expect
      .element(screen.getByRole("tab", { name: "Alpha" }))
      .toHaveAttribute("tabindex", "-1");
    await expect
      .element(screen.getByRole("tab", { name: "Beta" }))
      .toHaveAttribute("aria-controls", "sections-panel-beta");
  });

  test("clicking a tab selects it", async () => {
    const screen = await render(Tabs, {
      options,
      value: "alpha",
      ariaLabel: "Sections",
    });

    await screen.getByRole("tab", { name: "Gamma" }).click();

    await expect
      .element(screen.getByRole("tab", { name: "Gamma" }))
      .toHaveAttribute("aria-selected", "true");
  });

  test("arrow keys move selection and focus with wrap-around", async () => {
    const screen = await render(Tabs, {
      options,
      value: "gamma",
      ariaLabel: "Sections",
    });

    await screen.getByRole("tab", { name: "Gamma" }).click();
    await userEvent.keyboard("{ArrowRight}");

    const alpha = screen.getByRole("tab", { name: "Alpha" });
    await expect.element(alpha).toHaveAttribute("aria-selected", "true");
    expect(await alpha.element()).toBe(document.activeElement);

    await userEvent.keyboard("{ArrowLeft}");
    await expect
      .element(screen.getByRole("tab", { name: "Gamma" }))
      .toHaveAttribute("aria-selected", "true");
  });

  test("renders the active panel labelled by its tab when given children", async () => {
    const screen = await render(Tabs, {
      options,
      value: "beta",
      ariaLabel: "Sections",
      id: "sections",
      children: createRawSnippet((getValue: () => string) => ({
        render: () => `<p>Panel for ${getValue()}</p>`,
      })),
    });

    const panel = screen.getByRole("tabpanel");
    await expect.element(panel).toBeInTheDocument();
    await expect.element(panel).toHaveAttribute("id", "sections-panel-beta");
    await expect.element(panel).toHaveTextContent("Panel for beta");

    await screen.getByRole("tab", { name: "Alpha" }).click();
    await expect.element(panel).toHaveAttribute("id", "sections-panel-alpha");
  });
});
