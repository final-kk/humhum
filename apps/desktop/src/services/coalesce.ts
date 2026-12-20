export interface SingleFlightLatest<K, T> {
  schedule(key: K, value: T): void;
  cancelPending(key: K): void;
  clearAllPending(): void;
}

/**
 * Ensures at most one in-flight async invocation per key.
 * Newer values overwrite any queued pending value and are drained after settlement.
 */
export function createSingleFlightLatest<K, T>(
  worker: (key: K, value: T) => Promise<unknown>
): SingleFlightLatest<K, T> {
  const inFlight = new Set<K>();
  const pending = new Map<K, T>();

  const run = (key: K, initialValue: T): void => {
    inFlight.add(key);
    const step = (val: T): void => {
      let attempt: Promise<unknown>;
      try {
        attempt = Promise.resolve(worker(key, val));
      } catch (err) {
        attempt = Promise.reject(err);
      }
      attempt
        .catch(() => {
          // Worker rejections must not wedge future dispatches for this key.
        })
        .then(() => {
          if (pending.has(key)) {
            const nextVal = pending.get(key) as T;
            pending.delete(key);
            step(nextVal);
          } else {
            inFlight.delete(key);
          }
        });
    };
    step(initialValue);
  };

  return {
    schedule(key: K, value: T): void {
      if (inFlight.has(key)) {
        pending.set(key, value);
        return;
      }
      run(key, value);
    },
    cancelPending(key: K): void {
      pending.delete(key);
    },
    clearAllPending(): void {
      pending.clear();
    },
  };
}

export interface TrailingThrottle<T> {
  schedule(value: T): void;
  flush(overrideValue?: T): void;
  cancel(): void;
}

/**
 * Leading-and-trailing throttle keeping only the latest scheduled value per interval.
 */
export function createTrailingThrottle<T>(
  fn: (value: T) => void,
  intervalMs: number
): TrailingThrottle<T> {
  let lastRunAt = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let hasPending = false;
  let pendingValue!: T;

  const clearTimer = (): void => {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  };

  return {
    schedule(value: T): void {
      const now = Date.now();
      const elapsed = now - lastRunAt;
      if (elapsed >= intervalMs && timer === null) {
        lastRunAt = now;
        fn(value);
        return;
      }
      pendingValue = value;
      hasPending = true;
      if (timer === null) {
        const delay = Math.max(0, intervalMs - elapsed);
        timer = setTimeout(() => {
          timer = null;
          if (!hasPending) return;
          const next = pendingValue;
          hasPending = false;
          lastRunAt = Date.now();
          fn(next);
        }, delay);
      }
    },
    flush(...args: [] | [T]): void {
      clearTimer();
      if (args.length > 0) {
        hasPending = false;
        lastRunAt = Date.now();
        fn(args[0] as T);
      } else if (hasPending) {
        const next = pendingValue;
        hasPending = false;
        lastRunAt = Date.now();
        fn(next);
      }
    },
    cancel(): void {
      clearTimer();
      hasPending = false;
    },
  };
}

export interface RafLatest<T> {
  schedule(value: T): void;
  flush(): void;
  cancel(): void;
}

/**
 * Coalesces multiple updates within a single animation frame into one callback with the latest value.
 */
export function createRafLatest<T>(fn: (value: T) => void): RafLatest<T> {
  let frameHandle: number | ReturnType<typeof setTimeout> | null = null;
  let usingRaf = false;
  let hasPending = false;
  let pendingValue!: T;

  const cancelHandle = (): void => {
    if (frameHandle === null) return;
    if (usingRaf && typeof globalThis.cancelAnimationFrame === "function") {
      globalThis.cancelAnimationFrame(frameHandle as number);
    } else {
      clearTimeout(frameHandle as ReturnType<typeof setTimeout>);
    }
    frameHandle = null;
    usingRaf = false;
  };

  const runPending = (): void => {
    frameHandle = null;
    usingRaf = false;
    if (!hasPending) return;
    const latest = pendingValue;
    hasPending = false;
    fn(latest);
  };

  return {
    schedule(value: T): void {
      pendingValue = value;
      hasPending = true;
      if (frameHandle !== null) return;
      if (typeof globalThis.requestAnimationFrame === "function") {
        usingRaf = true;
        frameHandle = globalThis.requestAnimationFrame(runPending);
      } else {
        usingRaf = false;
        frameHandle = setTimeout(runPending, 0);
      }
    },
    flush(): void {
      cancelHandle();
      if (!hasPending) return;
      const latest = pendingValue;
      hasPending = false;
      fn(latest);
    },
    cancel(): void {
      cancelHandle();
      hasPending = false;
    },
  };
}
