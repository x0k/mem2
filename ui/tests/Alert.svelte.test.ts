import { createRawSnippet } from "svelte";
import { describe, expect, test } from "vitest";
import { render } from "vitest-browser-svelte";

import Alert from "../src/lib/Alert.svelte";

const text = (value: string) => createRawSnippet(() => ({ render: () => value }));

describe("Alert", () => {
  test("error variant uses the alert role", async () => {
    const screen = await render(Alert, {
      variant: "error",
      children: text("Something failed"),
    });

    await expect.element(screen.getByRole("alert")).toHaveTextContent("Something failed");
  });

  test("other variants use the status role", async () => {
    const screen = await render(Alert, {
      variant: "success",
      children: text("Saved"),
    });

    await expect.element(screen.getByRole("status")).toHaveTextContent("Saved");
    await expect.element(screen.getByRole("alert")).not.toBeInTheDocument();
  });
});
