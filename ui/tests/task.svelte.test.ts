import { expect, test } from "vitest";
import { render } from "vitest-browser-svelte";
import { userEvent } from "vitest/browser";

import TaskHarness from "./TaskHarness.svelte";

type Harness = {
  query: {
    calls: { args: readonly unknown[]; signal: AbortSignal }[];
    resolve: (index: number, value?: string) => void;
    reject: (index: number, error: unknown) => void;
  };
  lazyQuery: {
    calls: { args: readonly unknown[]; signal: AbortSignal }[];
    resolve: (index: number, value?: string) => void;
  };
  task: {
    calls: { args: readonly unknown[]; signal: AbortSignal }[];
    resolve: (index: number, value?: string) => void;
  };
  runTask: () => void;
  runLazyQuery: () => void;
  setArgs: (count: number, mode: string) => void;
};

const setup = async () => {
  const harness: Harness = {
    query: { calls: [], resolve: () => {}, reject: () => {} },
    lazyQuery: { calls: [], resolve: () => {} },
    task: { calls: [], resolve: () => {} },
    runTask: () => {},
    runLazyQuery: () => {},
    setArgs: () => {},
  };
  const screen = await render(TaskHarness, { harness });
  return { screen, harness };
};

test("createQuery loads once on mount and publishes the result", async () => {
  const { screen, harness } = await setup();

  // The reactive `$effect` runs with the mount: `initialValue` stays visible
  // until the first call resolves.
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("processing");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("seed");
  expect(harness.query.calls).toHaveLength(1);
  expect(harness.query.calls[0].args).toEqual([0, "exact"]);

  harness.query.resolve(0, "first load");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("first load");
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("success");
  expect(harness.query.calls).toHaveLength(1);
});

test("createQuery refetches when a dependency changes", async () => {
  const { screen, harness } = await setup();
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("seed");
  harness.query.resolve(0, "first load");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("first load");

  await userEvent.click(screen.getByRole("button", { name: /bump count/i }));
  await expect.element(screen.getByTestId("args")).toHaveTextContent("1:exact");
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("processing");

  expect(harness.query.calls).toHaveLength(2);
  expect(harness.query.calls[1].args).toEqual([1, "exact"]);

  harness.query.resolve(1, "second load");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("second load");
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("success");
});

test("createQuery refetches when a select changes", async () => {
  const { screen, harness } = await setup();
  harness.query.resolve(0, "first load");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("first load");

  await userEvent.selectOptions(screen.getByRole("combobox"), "fuzzy");
  await expect.element(screen.getByTestId("args")).toHaveTextContent("0:fuzzy");
  expect(harness.query.calls).toHaveLength(2);
  expect(harness.query.calls[1].args).toEqual([0, "fuzzy"]);

  harness.query.resolve(1, "fuzzy load");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("fuzzy load");
});

test("createQuery reports a failed load and keeps the last value", async () => {
  const { screen, harness } = await setup();
  harness.query.resolve(0, "kept value");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("kept value");

  await userEvent.click(screen.getByRole("button", { name: /bump count/i }));
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("processing");

  harness.query.reject(1, new Error("server said no"));
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("failed");
  await expect.element(screen.getByTestId("query-error")).toHaveTextContent("error");
  // Data from the last successful load stays visible.
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("kept value");
});

test("createTask drives the DOM through processing to success", async () => {
  const { screen, harness } = await setup();
  await expect.element(screen.getByTestId("task-status")).toHaveTextContent("idle");
  expect(harness.task.calls).toHaveLength(0);

  harness.runTask();
  expect(harness.task.calls).toHaveLength(1);
  await expect.element(screen.getByTestId("task-status")).toHaveTextContent("processing");

  harness.task.resolve(0, "done");
  await expect.element(screen.getByTestId("task-status")).toHaveTextContent("success");
});

test("a query without deps loads nothing until the caller runs it", async () => {
  const { screen, harness } = await setup();
  await expect.element(screen.getByTestId("lazy-status")).toHaveTextContent("idle");
  await expect.element(screen.getByTestId("lazy-value")).toHaveTextContent("none");
  expect(harness.lazyQuery.calls).toHaveLength(0);

  await userEvent.click(screen.getByRole("button", { name: /run lazy query/i }));
  await expect.element(screen.getByTestId("lazy-status")).toHaveTextContent("processing");
  expect(harness.lazyQuery.calls).toHaveLength(1);

  harness.lazyQuery.resolve(0, "loaded");
  await expect.element(screen.getByTestId("lazy-value")).toHaveTextContent("loaded");
  await expect.element(screen.getByTestId("lazy-status")).toHaveTextContent("success");
});

test("a dependency change while a load is in flight supersedes it", async () => {
  const { screen, harness } = await setup();
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("seed");
  expect(harness.query.calls[0].signal.aborted).toBe(false);

  // No load has settled yet: `abortPrevious` cancels the in-flight request.
  await userEvent.click(screen.getByRole("button", { name: /bump count/i }));
  expect(harness.query.calls).toHaveLength(2);
  expect(harness.query.calls[0].signal.aborted).toBe(true);
  expect(harness.query.calls[1].args).toEqual([1, "exact"]);

  harness.query.resolve(1, "only the latest");
  harness.query.resolve(0, "stale");
  await expect.element(screen.getByTestId("query-value")).toHaveTextContent("only the latest");
  await expect.element(screen.getByTestId("query-status")).toHaveTextContent("success");
});
