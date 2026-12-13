/**
 * Shared scaffolding for the task/query runtime tests.
 *
 * Every `execute` in these tests hands back a controllable deferred, so the
 * tests decide when a task settles instead of racing wall-clock sleeps. The
 * deferred also mirrors what a real `fetch` does with an `AbortSignal`: it
 * rejects as soon as the signal aborts.
 */

export type Call<T extends readonly unknown[] = unknown[]> = {
  args: T;
  signal: AbortSignal;
  resolve: (value: string) => void;
  reject: (error: unknown) => void;
  promise: Promise<string>;
};

export type Recorder<T extends readonly unknown[] = unknown[]> = {
  calls: Call<T>[];
  /** A `TaskOptions.execute` that records each invocation. */
  execute: (signal: AbortSignal, ...args: T) => Promise<string>;
  last: () => Call<T>;
  /** Resolves the call `index` was started with. */
  resolve: (index: number, value?: string) => void;
  rejects: (index: number, error: unknown) => void;
};

export function recorder<T extends readonly unknown[] = unknown[]>(): Recorder<T> {
  const calls: Call<T>[] = [];
  return {
    calls,
    execute: (signal: AbortSignal, ...args: T) => {
      const { promise, resolve, reject } = Promise.withResolvers<string>();
      signal.addEventListener(
        "abort",
        () => reject(signal.reason instanceof Error ? signal.reason : new Error("aborted")),
        { once: true },
      );
      calls.push({ args, signal, resolve, reject, promise });
      return promise;
    },
    last: () => calls[calls.length - 1],
    resolve: (index, value = `result ${index}`) => calls[index].resolve(value),
    rejects: (index, error) => calls[index].reject(error),
  };
}

/** Settles the promise chain the task hooks onto its `execute` promise with. */
export function flush() {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

/** Waits for a real (short) timer to fire, e.g. a task timeout. */
export function settle(ms: number) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export const aborted = (error: unknown) => error instanceof Error && /abort/i.test(error.message);
