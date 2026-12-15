import { untrack } from "svelte";

export type Status = "idle" | "processing" | "success" | "failed";

export interface AbstractTaskState<S extends Status> {
  status: S;
}

export type TaskFailureReason = "timeout" | "aborted" | "error";

export interface AbstractFailedTask<
  R extends TaskFailureReason,
> extends AbstractTaskState<"failed"> {
  reason: R;
}

export interface TaskFailedByError<E> extends AbstractFailedTask<"error"> {
  error: E;
}

export type FailedTask<E> =
  | TaskFailedByError<E>
  | AbstractFailedTask<"timeout">
  | AbstractFailedTask<"aborted">;

export interface ProcessingTask<T, R> extends AbstractTaskState<"processing"> {
  delayed: boolean;
  args: T;
  promise: Promise<R>;
  abortController: AbortController;
}

export type TaskState<T, R, E> =
  | AbstractTaskState<"idle">
  | ProcessingTask<T, R>
  | AbstractTaskState<"success">
  | FailedTask<E>;

export type TasksCombinatorDecision = boolean | "abort" | "untrack";

export type TasksCombinator<T, R, E> = (state: TaskState<T, R, E>) => TasksCombinatorDecision;

export interface TaskOptions<T extends ReadonlyArray<unknown>, R, E> {
  execute: (signal: AbortSignal, ...args: T) => Promise<R>;
  onSuccess?: (result: R, ...args: T) => void;
  onFailure?: (failure: FailedTask<E>, ...args: T) => void;
  /**
   * @default waitPrevious
   */
  combinator?: TasksCombinator<T, R, E>;
  /**
   * @default 500
   */
  delayedMs?: number;
  /**
   * @default 8000. `0` disables the timeout entirely — for explicit
   * user-driven long operations (imports) that have their own cancel
   * path; a wall-clock cap there only kills healthy work.
   */
  timeoutMs?: number;
}

/** Forget the previous task. */
export const forgetPrevious = (): TasksCombinatorDecision => true;

/** Abort the previous task. */
export const abortPrevious = (): TasksCombinatorDecision => "abort";

/** Ignore new tasks until the previous task is completed. */
export const waitPrevious = ({ status }: { status: Status }): TasksCombinatorDecision =>
  status !== "processing";

export function throttle<T, R, E>(
  combinator: TasksCombinator<T, R, E>,
  delayedMs: number,
): TasksCombinator<T, R, E> {
  let nextCallAfter = 0;
  return (state) => {
    const now = Date.now();
    if (now < nextCallAfter) {
      return false;
    }
    nextCallAfter = now + delayedMs;
    return combinator(state);
  };
}

export class InitializationError<T, R, E> {
  constructor(public readonly state: TaskState<T, R, E>) {}
}

export class CompletionError<E> {
  constructor(public readonly state: FailedTask<E>) {}
}

export interface Task<T extends ReadonlyArray<unknown>, R, E> {
  readonly state: Readonly<TaskState<T, R, E>>;
  readonly status: Status;
  readonly isSuccess: boolean;
  readonly isFailed: boolean;
  readonly isProcessing: boolean;
  readonly isDelayed: boolean;
  matches<S extends Status>(
    status: S,
  ): this is Task<T, R, E> & {
    status: S;
    state: Readonly<Extract<TaskState<T, R, E>, AbstractTaskState<S>>>;
  };
  /**
   * Initiates the task without waiting for its result.
   * Any side effects or failures are handled internally.
   */
  run(...args: T): void;

  /**
   * Initiates the task and returns a promise that resolves when the task completes.
   * Use this method when you need to handle the result or catch errors.
   * @throws {InitializationError} if combinator returns `false`.
   * @throws {CompletionError} if the task was aborted or timed out.
   */
  runAsync(...args: T): Promise<R>;

  /**
   * Aborts the ongoing task if it is currently processing.
   * The task will fail with an "aborted" reason and trigger any associated failure callbacks.
   */
  abort(): void;

  /**
   * Cancels the ongoing task silently (without `onFailure`) and returns it to `idle`.
   */
  clear(): void;
}

export function createTask<T extends ReadonlyArray<unknown>, R = unknown, E = unknown>(
  options: TaskOptions<T, R, E>,
): Task<T, R, E> {
  const delayedMs = $derived(options.delayedMs ?? 500);
  const timeoutMs = $derived(options.timeoutMs ?? 8000);
  const combinator = $derived(options.combinator ?? waitPrevious);

  let state = $state.raw<TaskState<T, R, E>>({
    status: "idle",
  });
  let delayedCallbackId: ReturnType<typeof setTimeout> | undefined;
  let timeoutCallbackId: ReturnType<typeof setTimeout> | undefined;

  function clearTimeouts() {
    clearTimeout(delayedCallbackId);
    clearTimeout(timeoutCallbackId);
  }

  function abort(processing: ProcessingTask<T, R>) {
    processing.abortController.abort();
  }

  function armTimeout(promise: Promise<R>, args: T) {
    clearTimeout(timeoutCallbackId);
    timeoutCallbackId = undefined;
    if (timeoutMs <= 0) return;
    timeoutCallbackId = setTimeout(() => {
      if (state.status !== "processing" || state.promise !== promise) return;
      abort(state);
      state = { status: "failed", reason: "timeout" };
      options.onFailure?.(state, ...args);
    }, timeoutMs);
  }

  function runEffect(promise: Promise<R>, effect: () => void) {
    if (state.status === "failed") {
      throw new CompletionError(state);
    }
    if (state.status === "processing" && state.promise === promise) {
      clearTimeouts();
      effect();
    }
  }

  function initAbortController(decision: TasksCombinatorDecision) {
    if (state.status === "processing") {
      if (decision !== "abort") {
        return state.abortController;
      }
      abort(state);
    }
    return new AbortController();
  }

  async function run(decision: TasksCombinatorDecision, args: T): Promise<R> {
    if (decision === false) {
      throw new InitializationError(state);
    }
    const abortController = initAbortController(decision);
    const cleanPromise = options.execute(abortController.signal, ...args);
    if (decision === "untrack") {
      return cleanPromise;
    }
    const promise = cleanPromise.then(
      (result) => {
        runEffect(promise, () => {
          state = { status: "success" };
          options.onSuccess?.(result, ...args);
        });
        return result;
      },
      (error: unknown) => {
        runEffect(promise, () => {
          state = { status: "failed", reason: "error", error: error as E };
          options.onFailure?.(state, ...args);
        });
        return Promise.reject(error);
      },
    );
    state = {
      status: "processing",
      delayed: task.isDelayed,
      args,
      promise,
      abortController,
    };
    clearTimeouts();
    delayedCallbackId = setTimeout(() => {
      if (state.status !== "processing" || state.promise !== promise) return;
      state = {
        ...state,
        delayed: true,
      };
    }, delayedMs);
    armTimeout(promise, args);
    return promise;
  }

  // Call `combinator` synchronously so an initialization error reaches `run`.
  function decideAndRun(args: T) {
    return untrack(() => run(combinator(state), args));
  }

  const task: Task<T, R, E> = {
    get state() {
      return state;
    },
    get status() {
      return state.status;
    },
    get isSuccess() {
      return state.status === "success";
    },
    get isFailed() {
      return state.status === "failed";
    },
    get isProcessing() {
      return state.status === "processing";
    },
    get isDelayed() {
      return state.status === "processing" && state.delayed;
    },
    matches<S extends Status>(
      status: S,
    ): this is Task<T, R, E> & {
      status: S;
      state: Readonly<Extract<TaskState<T, R, E>, AbstractTaskState<S>>>;
    } {
      return state.status === status;
    },
    run(...args) {
      void decideAndRun(args).catch(() => {});
    },
    runAsync(...args) {
      return decideAndRun(args);
    },
    abort() {
      untrack(() => {
        if (state.status !== "processing") return;
        const { args } = state;
        abort(state);
        clearTimeouts();
        state = { status: "failed", reason: "aborted" };
        options.onFailure?.(state, ...args);
      });
    },
    clear() {
      untrack(() => {
        if (state.status === "processing") {
          abort(state);
          clearTimeouts();
        }
        state = { status: "idle" };
      });
    },
  };
  return task;
}

export type QueryOptions<T extends ReadonlyArray<unknown>, R = unknown, E = unknown> = TaskOptions<
  T,
  R,
  E
> & {
  initialValue?: NoInfer<R>;
  /**
   * Reactive values to pass to `execute`. If omitted, automatic loading is
   * disabled and the caller must invoke `run` itself.
   */
  deps?: () => T;
  /**
   * @default abortPrevious
   */
  combinator?: TasksCombinator<T, R, E>;
};

export interface Query<
  T extends ReadonlyArray<unknown>,
  R = unknown,
  E = unknown,
  Result = R | undefined,
> extends Task<T, R, E> {
  readonly error: FailedTask<E> | undefined;
  current: Result;
}

export function createQuery<T extends ReadonlyArray<unknown> = [], R = unknown, E = unknown>(
  options: QueryOptions<T, R, E> & { initialValue: NoInfer<R> },
): Query<T, R, E, R>;
export function createQuery<T extends ReadonlyArray<unknown> = [], R = unknown, E = unknown>(
  options: QueryOptions<T, R, E>,
): Query<T, R, E>;
export function createQuery<T extends ReadonlyArray<unknown> = [], R = unknown, E = unknown>(
  options: QueryOptions<T, R, E>,
) {
  let value = $derived<R | undefined>(options.initialValue);

  const task = createTask(
    Object.setPrototypeOf(
      {
        onSuccess(result: R, ...args: T) {
          value = result;
          options.onSuccess?.(result, ...args);
        },
        get combinator() {
          return options.combinator ?? abortPrevious;
        },
      },
      options,
    ) as TaskOptions<T, R, E>,
  );

  $effect(() => {
    if (options.deps === undefined) {
      return;
    }
    task.run(...options.deps());
    return () => {
      task.abort();
    };
  });

  return Object.setPrototypeOf(
    {
      get error() {
        const current = task.state;
        return current.status === "failed" ? current : undefined;
      },
      get current() {
        return value;
      },
      set current(next: R | undefined) {
        value = next;
      },
    },
    task,
  ) as Query<T, R, E>;
}

/**
 * Wraps an action with a debounce delay.
 * Cancellation is delegated to the caller — aborting the signal before the next
 * call is what produces the debounce effect. Pairs naturally with `abortPrevious`.
 */
export function debounce<T extends ReadonlyArray<unknown>, R>(
  action: (signal: AbortSignal, ...args: T) => Promise<R>,
  getDebounceMs = () => 300,
) {
  return (signal: AbortSignal, ...args: T): Promise<R> => {
    if (signal.aborted) {
      return Promise.reject(signal.reason as Error);
    }

    const debounceMs = getDebounceMs();
    if (debounceMs < 0) return action(signal, ...args);

    const { promise, resolve, reject } = Promise.withResolvers<R>();
    const id = setTimeout(() => resolve(action(signal, ...args)), debounceMs);

    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(id);
        reject(signal.reason);
      },
      { once: true },
    );

    return promise;
  };
}
