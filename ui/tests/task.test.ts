import { afterEach, describe, expect, it, vi } from "vitest";

import {
  abortPrevious,
  CompletionError,
  createTask,
  debounce,
  forgetPrevious,
  InitializationError,
  throttle,
  waitPrevious,
} from "../src/lib/task.svelte";
import type { TaskState, TasksCombinatorDecision } from "../src/lib/task.svelte";
import { aborted, flush, recorder, settle } from "./taskTestUtils";

/** Short timings so the timer-driven cases do not slow the suite down. */
const FAST = { delayedMs: 100, timeoutMs: 200 };

/** Stand-ins for task states, for calling a combinator directly. */
const processingState: TaskState<[], string, unknown> = {
  status: "processing",
  delayed: false,
  args: [],
  promise: Promise.resolve("in flight"),
  abortController: new AbortController(),
};
const failedState: TaskState<[], string, unknown> = {
  status: "failed",
  reason: "error",
  error: "nope",
};

afterEach(() => {
  vi.useRealTimers();
});

describe("createTask", () => {
  describe("state machine", () => {
    it("starts idle", () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({ execute: rec.execute, ...FAST });

      expect(task.status).toBe("idle");
      expect(task.state).toEqual({ status: "idle" });
      expect(task.isSuccess).toBe(false);
      expect(task.isFailed).toBe(false);
      expect(task.isProcessing).toBe(false);
      expect(task.isDelayed).toBe(false);
      expect(rec.calls).toHaveLength(0);
    });

    it("goes idle to processing to success and reports the result", async () => {
      const rec = recorder();
      const onSuccess = vi.fn();
      const task = createTask<[number], string, unknown>({
        execute: rec.execute,
        onSuccess,
        ...FAST,
      });

      const pending = task.runAsync(7);
      expect(task.isProcessing).toBe(true);
      expect(task.matches("processing")).toBe(true);
      expect(task.state).toMatchObject({ status: "processing", args: [7], delayed: false });

      rec.resolve(0, "seven");
      await expect(pending).resolves.toBe("seven");

      expect(task.status).toBe("success");
      expect(task.isSuccess).toBe(true);
      expect(task.state).toEqual({ status: "success" });
      expect(onSuccess).toHaveBeenCalledWith("seven", 7);
    });

    it("reports an execute rejection as a failed task carrying the error", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({ execute: rec.execute, onFailure, ...FAST });

      const pending = task.runAsync();
      const boom = new Error("boom");
      rec.rejects(0, boom);

      await expect(pending).rejects.toBe(boom);
      expect(task.isFailed).toBe(true);
      expect(task.matches("failed")).toBe(true);
      expect(task.state).toMatchObject({ status: "failed", reason: "error", error: boom });
      expect(onFailure).toHaveBeenCalledTimes(1);
      expect(onFailure.mock.calls[0][0]).toMatchObject({
        status: "failed",
        reason: "error",
        error: boom,
      });
    });

    it("run() fires without awaiting and never rejects", async () => {
      const rec = recorder();
      const onSuccess = vi.fn();
      const task = createTask<[], string, unknown>({ execute: rec.execute, onSuccess, ...FAST });

      task.run();
      expect(task.isProcessing).toBe(true);
      rec.resolve(0, "value");
      await flush();

      expect(onSuccess).toHaveBeenCalledWith("value");
      expect(task.isSuccess).toBe(true);
    });
  });

  describe("delayed flag", () => {
    it("flips isDelayed only after delayedMs and clears on completion", async () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        delayedMs: 40,
        timeoutMs: 5000,
      });

      task.run();
      expect(task.isDelayed).toBe(false);

      await settle(60);
      expect(task.isDelayed).toBe(true);
      expect(task.status).toBe("processing");

      rec.resolve(0, "late");
      await flush();
      expect(task.isDelayed).toBe(false);
      expect(task.isSuccess).toBe(true);
    });

    it("a task that finishes early never becomes delayed", async () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({ execute: rec.execute, ...FAST });

      task.run();
      rec.resolve(0, "quick");
      await settle(150);

      expect(task.isDelayed).toBe(false);
      expect(task.isSuccess).toBe(true);
    });
  });

  describe("timeout", () => {
    it("fails with reason timeout and aborts the signal", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        onFailure,
        delayedMs: 5000,
        timeoutMs: 30,
      });

      const pending = task.runAsync();
      // Attach the handler straight away: the timeout rejects the promise while
      // the test is still waiting for the timer to fire.
      const rejection = pending.then(
        (value) => value,
        (reason) => reason,
      );
      await settle(60);

      expect(task.state).toEqual({ status: "failed", reason: "timeout" });
      expect(rec.last().signal.aborted).toBe(true);
      expect(onFailure).toHaveBeenCalledWith({ status: "failed", reason: "timeout" });

      const reason = await rejection;
      expect(reason).toBeInstanceOf(CompletionError);
      expect((reason as CompletionError<unknown>).state).toEqual({
        status: "failed",
        reason: "timeout",
      });
      // `CompletionError` does not extend `Error`.
      expect(reason).not.toBeInstanceOf(Error);
    });

    it("a completion inside the timeout window cancels the timeout", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        onFailure,
        delayedMs: 5000,
        timeoutMs: 60,
      });

      task.run();
      await settle(20);
      rec.resolve(0, "in time");
      await flush();
      await settle(80);

      expect(task.isSuccess).toBe(true);
      expect(onFailure).not.toHaveBeenCalled();
      expect(rec.last().signal.aborted).toBe(false);
    });

    it("timeoutMs: 0 disables the timeout", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        onFailure,
        delayedMs: 5000,
        timeoutMs: 0,
      });

      task.run();
      await settle(80);

      expect(task.isProcessing).toBe(true);
      expect(onFailure).not.toHaveBeenCalled();
      rec.resolve(0, "done");
      await flush();
      expect(task.isSuccess).toBe(true);
    });

    it("resolving after the timeout rejects with CompletionError instead of succeeding", async () => {
      // An execute that ignores the abort signal and resolves late
      // must not flip the timed-out task back to success.
      const deferred = Promise.withResolvers<string>();
      const onSuccess = vi.fn();
      const task = createTask<[], string, unknown>({
        execute: () => deferred.promise,
        onSuccess,
        delayedMs: 5000,
        timeoutMs: 30,
      });

      const pending = task.runAsync();
      const rejectionPromise = pending.catch((reason) => reason);
      await settle(60);
      expect(task.state).toEqual({ status: "failed", reason: "timeout" });

      deferred.resolve("too late");
      const rejection = await rejectionPromise;
      expect(rejection).toBeInstanceOf(CompletionError);
      expect((rejection as CompletionError<unknown>).state).toEqual({
        status: "failed",
        reason: "timeout",
      });
      expect(task.state).toEqual({ status: "failed", reason: "timeout" });
      expect(onSuccess).not.toHaveBeenCalled();
    });
  });

  describe("abort and clear", () => {
    it("abort() fails the task with reason aborted and notifies onFailure", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[string], string, unknown>({
        execute: rec.execute,
        onFailure,
        ...FAST,
      });

      const pending = task.runAsync("args");
      task.abort();

      expect(task.state).toEqual({ status: "failed", reason: "aborted" });
      expect(rec.last().signal.aborted).toBe(true);
      // The failure callback sees the arguments the task was started with.
      expect(onFailure).toHaveBeenCalledWith({ status: "failed", reason: "aborted" }, "args");

      const rejection = await pending.catch((reason) => reason);
      expect(rejection).toBeInstanceOf(CompletionError);
      expect((rejection as CompletionError<unknown>).state).toEqual({
        status: "failed",
        reason: "aborted",
      });
    });

    it("resolving after abort() rejects with CompletionError instead of succeeding", async () => {
      // An execute that ignores the abort signal and resolves late
      // must not flip the aborted task back to success.
      const deferred = Promise.withResolvers<string>();
      const onSuccess = vi.fn();
      const task = createTask<[], string, unknown>({
        execute: () => deferred.promise,
        onSuccess,
        ...FAST,
      });

      const pending = task.runAsync();
      task.abort();
      deferred.resolve("too late");

      const rejection = await pending.catch((reason) => reason);
      expect(rejection).toBeInstanceOf(CompletionError);
      expect((rejection as CompletionError<unknown>).state).toEqual({
        status: "failed",
        reason: "aborted",
      });
      expect(task.state).toEqual({ status: "failed", reason: "aborted" });
      expect(onSuccess).not.toHaveBeenCalled();
    });

    it("abort() on a non-processing task is a no-op", () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({ execute: rec.execute, onFailure, ...FAST });

      task.abort();
      expect(task.status).toBe("idle");
      task.run();
      task.abort();
      task.abort();

      expect(rec.calls).toHaveLength(1);
      expect(onFailure).toHaveBeenCalledTimes(1);
    });

    it("clear() returns to idle silently, aborting an in-flight task", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[], string, unknown>({ execute: rec.execute, onFailure, ...FAST });

      const pending = task.runAsync();
      task.clear();

      expect(task.state).toEqual({ status: "idle" });
      expect(rec.last().signal.aborted).toBe(true);
      expect(onFailure).not.toHaveBeenCalled();
      await expect(pending).rejects.toSatisfy(aborted);

      task.run();
      expect(task.isProcessing).toBe(true);
    });
  });

  describe("combinators", () => {
    it("the exported predicates decide directly", () => {
      // `forgetPrevious`/`abortPrevious` ignore the state entirely.
      expect(forgetPrevious()).toBe(true);
      expect(abortPrevious()).toBe("abort");
      expect(waitPrevious(processingState)).toBe(false);
      expect(waitPrevious({ status: "idle" })).toBe(true);
      expect(waitPrevious({ status: "success" })).toBe(true);
      expect(waitPrevious(failedState)).toBe(true);
    });

    it("waitPrevious is the default and refuses new runs while processing", async () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({ execute: rec.execute, ...FAST });

      task.run();
      expect(rec.calls).toHaveLength(1);

      await expect(task.runAsync()).rejects.toBeInstanceOf(InitializationError);
      await expect(task.runAsync()).rejects.toBeInstanceOf(InitializationError);
      expect(rec.calls).toHaveLength(1);
      expect(task.status).toBe("processing");

      rec.resolve(0, "first");
      await flush();
      expect(task.isSuccess).toBe(true);

      task.run();
      expect(rec.calls).toHaveLength(2);
      rec.resolve(1, "second");
      await flush();
      expect(task.isSuccess).toBe(true);
    });

    it("run() swallows an InitializationError instead of leaking it", () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        combinator: () => false,
        ...FAST,
      });

      expect(() => task.run()).not.toThrow();
      expect(rec.calls).toHaveLength(0);
      expect(task.status).toBe("idle");
    });

    it("InitializationError carries the state that caused the refusal", async () => {
      const rec = recorder();
      const task = createTask<[], string, unknown>({ execute: rec.execute, ...FAST });
      task.run();

      const error = await task.runAsync().then(
        () => undefined,
        (reason) => reason,
      );
      expect(error).toBeInstanceOf(InitializationError);
      expect((error as InitializationError<[], string, unknown>).state).toBe(task.state);
      task.abort();
    });

    it("abortPrevious aborts the in-flight task and only the latest writes", async () => {
      const rec = recorder();
      const onSuccess = vi.fn();
      const task = createTask<[string], string, unknown>({
        execute: rec.execute,
        onSuccess,
        combinator: abortPrevious,
        ...FAST,
      });

      const first = task.runAsync("first");
      const second = task.runAsync("second");

      expect(rec.calls).toHaveLength(2);
      expect(rec.calls[0].signal.aborted).toBe(true);
      expect(rec.calls[1].signal.aborted).toBe(false);
      expect(task.state).toMatchObject({ status: "processing", args: ["second"] });

      // The signal the aborted task was handed rejects, which is what makes
      // its promise fail; the state itself was already taken over by the
      // newer task, so this surfaces as the abort reason, not a
      // CompletionError.
      await expect(first).rejects.toSatisfy(aborted);

      rec.resolve(1, "second result");
      await expect(second).resolves.toBe("second result");
      expect(onSuccess).toHaveBeenCalledTimes(1);
      expect(onSuccess).toHaveBeenCalledWith("second result", "second");
      expect(task.isSuccess).toBe(true);
    });

    it("forgetPrevious lets both tasks finish but only the latest writes", async () => {
      const rec = recorder();
      const onSuccess = vi.fn();
      const task = createTask<[string], string, unknown>({
        execute: rec.execute,
        onSuccess,
        combinator: forgetPrevious,
        ...FAST,
      });

      const first = task.runAsync("first");
      const second = task.runAsync("second");

      expect(rec.calls).toHaveLength(2);
      expect(rec.calls[0].signal.aborted).toBe(false);

      rec.resolve(1, "second result");
      await expect(second).resolves.toBe("second result");
      expect(task.isSuccess).toBe(true);

      // The forgotten task still resolves for its own caller, but cannot
      // overwrite the state the newer task wrote.
      rec.resolve(0, "stale result");
      await expect(first).resolves.toBe("stale result");
      expect(onSuccess).toHaveBeenCalledTimes(1);
      expect(onSuccess).toHaveBeenCalledWith("second result", "second");
      expect(task.state).toEqual({ status: "success" });
    });

    it("a forgotten task that fails after its replacement cannot write the failure", async () => {
      const rec = recorder();
      const onFailure = vi.fn();
      const task = createTask<[string], string, unknown>({
        execute: rec.execute,
        onFailure,
        combinator: forgetPrevious,
        ...FAST,
      });

      const first = task.runAsync("first");
      const second = task.runAsync("second");
      rec.resolve(1, "winner");
      await expect(second).resolves.toBe("winner");

      rec.rejects(0, new Error("stale failure"));
      await expect(first).rejects.toThrow("stale failure");

      expect(task.isSuccess).toBe(true);
      expect(onFailure).not.toHaveBeenCalled();
    });

    it("untrack runs the action and hands back the raw promise", async () => {
      const rec = recorder();
      const onSuccess = vi.fn();
      let calls = 0;
      const task = createTask<[], string, unknown>({
        execute: rec.execute,
        onSuccess,
        combinator: () => (++calls === 1 ? true : "untrack"),
        ...FAST,
      });

      task.run();
      rec.resolve(0, "first");
      await flush();
      expect(task.isSuccess).toBe(true);

      const untracked = task.runAsync();
      expect(rec.calls).toHaveLength(2);
      expect(task.isSuccess).toBe(true);

      rec.resolve(1, "untracked");
      await expect(untracked).resolves.toBe("untracked");
      expect(task.isSuccess).toBe(true);
      expect(onSuccess).toHaveBeenCalledTimes(1);

      // An untracked failure cannot fail the task either.
      const failing = task.runAsync();
      rec.rejects(2, new Error("untracked failure"));
      await expect(failing).rejects.toThrow("untracked failure");
      expect(task.isSuccess).toBe(true);
      expect(task.isFailed).toBe(false);
    });
  });
});

describe("throttle", () => {
  it("refuses every call inside the window and passes later ones through", async () => {
    vi.useFakeTimers();
    const rec = recorder();
    const task = createTask<[number], string, unknown>({
      execute: rec.execute,
      combinator: throttle(forgetPrevious, 1000),
      delayedMs: 10000,
      timeoutMs: 10000,
    });

    task.run(1);
    expect(rec.calls).toHaveLength(1);

    await expect(task.runAsync(2)).rejects.toBeInstanceOf(InitializationError);
    vi.advanceTimersByTime(999);
    await expect(task.runAsync(3)).rejects.toBeInstanceOf(InitializationError);
    expect(rec.calls).toHaveLength(1);

    vi.advanceTimersByTime(1);
    task.run(4);
    expect(rec.calls).toHaveLength(2);
    expect(rec.calls[1].args).toEqual([4]);
    task.abort();
  });

  it("slides the window on each accepted call", async () => {
    vi.useFakeTimers();
    const rec = recorder();
    const task = createTask<[], string, unknown>({
      execute: rec.execute,
      combinator: throttle(forgetPrevious, 500),
      delayedMs: 10000,
      timeoutMs: 10000,
    });

    task.run();
    vi.advanceTimersByTime(400);
    await expect(task.runAsync()).rejects.toBeInstanceOf(InitializationError);
    vi.advanceTimersByTime(100);
    task.run();
    expect(rec.calls).toHaveLength(2);
    task.abort();
  });

  it("throttles before the wrapped combinator sees the state", () => {
    vi.useFakeTimers();
    const decision = vi.fn((): TasksCombinatorDecision => true);
    const throttled = throttle(decision, 300);

    expect(throttled({ status: "idle" })).toBe(true);
    expect(throttled(processingState)).toBe(false);
    expect(throttled({ status: "idle" })).toBe(false);
    expect(decision).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(300);
    expect(throttled(processingState)).toBe(true);
    expect(decision).toHaveBeenCalledTimes(2);
  });
});

describe("debounce", () => {
  it("delays the action and hands it the same signal", async () => {
    vi.useFakeTimers();
    const action = vi.fn(async (_signal: AbortSignal, value: string) => `result ${value}`);
    const debounced = debounce(action, () => 300);
    const controller = new AbortController();

    const pending = debounced(controller.signal, "value");
    expect(action).not.toHaveBeenCalled();

    vi.advanceTimersByTime(299);
    expect(action).not.toHaveBeenCalled();

    vi.advanceTimersByTime(1);
    await expect(pending).resolves.toBe("result value");
    expect(action.mock.calls[0][0]).toBe(controller.signal);
    expect(action.mock.calls[0][1]).toBe("value");
  });

  it("reads the delay on every call", async () => {
    vi.useFakeTimers();
    let delay = 400;
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action, () => delay);

    const slow = debounced(new AbortController().signal, "slow");
    delay = 100;
    const fast = debounced(new AbortController().signal, "fast");

    vi.advanceTimersByTime(100);
    await expect(fast).resolves.toBe("fast");
    expect(action).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(300);
    await expect(slow).resolves.toBe("slow");
    expect(action).toHaveBeenCalledTimes(2);
  });

  it("a negative delay calls the action straight away", async () => {
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action, () => -1);

    await expect(debounced(new AbortController().signal, "now")).resolves.toBe("now");
    expect(action).toHaveBeenCalledTimes(1);
  });

  it("defaults to 300ms when no delay getter is given", async () => {
    vi.useFakeTimers();
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action);

    const pending = debounced(new AbortController().signal, "value");
    vi.advanceTimersByTime(299);
    expect(action).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    await expect(pending).resolves.toBe("value");
  });

  it("rejects immediately when the signal is already aborted", async () => {
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action, () => 0);
    const controller = new AbortController();
    controller.abort();

    await expect(debounced(controller.signal, "value")).rejects.toThrow(/abort/i);
    expect(action).not.toHaveBeenCalled();
  });

  it("cancels the pending call when the signal aborts inside the window", async () => {
    vi.useFakeTimers();
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action, () => 300);
    const controller = new AbortController();

    const pending = debounced(controller.signal, "value");
    vi.advanceTimersByTime(100);
    controller.abort();

    await expect(pending).rejects.toThrow(/abort/i);
    vi.advanceTimersByTime(1000);
    expect(action).not.toHaveBeenCalled();
  });

  it("does not coalesce on its own: every call owns a timer", async () => {
    vi.useFakeTimers();
    const action = vi.fn(async (_signal: AbortSignal, value: string) => value);
    const debounced = debounce(action, () => 200);

    const first = debounced(new AbortController().signal, "a");
    const second = debounced(new AbortController().signal, "b");
    expect(action).not.toHaveBeenCalled();

    vi.advanceTimersByTime(200);
    await expect(first).resolves.toBe("a");
    await expect(second).resolves.toBe("b");
    expect(action).toHaveBeenCalledTimes(2);
  });

  it("collapses a burst into one action when paired with abortPrevious", async () => {
    vi.useFakeTimers();
    const action = vi.fn(async (_signal: AbortSignal, value: string) => `result ${value}`);
    const debounced = debounce(action, () => 200);
    const task = createTask<[string], string, unknown>({
      execute: debounced,
      combinator: abortPrevious,
      delayedMs: 10000,
      timeoutMs: 10000,
    });

    const superseded = task.runAsync("a").catch(() => undefined);
    const dropped = task.runAsync("b").catch(() => undefined);
    const latest = task.runAsync("c");
    expect(action).not.toHaveBeenCalled();

    vi.advanceTimersByTime(200);
    expect(action).toHaveBeenCalledTimes(1);
    expect(action.mock.calls[0][1]).toBe("c");

    await expect(latest).resolves.toBe("result c");
    await expect(superseded).resolves.toBeUndefined();
    await expect(dropped).resolves.toBeUndefined();
    expect(task.isSuccess).toBe(true);
  });
});
