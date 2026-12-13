import { createRawSnippet } from "svelte";
import { describe, expect, test } from "vitest";
import { render } from "vitest-browser-svelte";

import Field from "../src/lib/Field.svelte";

const input = () =>
  createRawSnippet(() => ({ render: () => '<input id="name-field" type="text" />' }));

describe("Field", () => {
  test("associates the label with the control via forId", async () => {
    const screen = await render(Field, {
      label: "Name",
      forId: "name-field",
      children: input(),
    });

    // The label gives the input its accessible name.
    await expect.element(screen.getByRole("textbox", { name: "Name" })).toBeInTheDocument();
    await expect.element(screen.getByText("Name")).toBeInTheDocument();
  });

  test("shows the hint when there is no error", async () => {
    const screen = await render(Field, {
      label: "Name",
      hint: "As it appears on the card",
      children: input(),
    });

    await expect.element(screen.getByText("As it appears on the card")).toBeInTheDocument();
  });

  test("shows the error instead of the hint", async () => {
    const screen = await render(Field, {
      label: "Name",
      hint: "As it appears on the card",
      error: "Name is required",
      children: input(),
    });

    await expect.element(screen.getByText("Name is required")).toBeInTheDocument();
    await expect.element(screen.getByText("As it appears on the card")).not.toBeInTheDocument();
  });
});
