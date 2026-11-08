// One shared clock for the elapsed times on screen (spec 9.3). It ticks only while something is
// subscribed, so a board with no active worker mounted runs no timer at all.

export interface Clock {
  subscribe: (listener: () => void) => () => void;
  /** The time of the last tick; stable between ticks, as `useSyncExternalStore` needs. */
  getNow: () => number;
}

export function createClock(intervalMs = 1000, now: () => number = Date.now): Clock {
  const listeners = new Set<() => void>();
  let current = now();
  let timer: ReturnType<typeof setInterval> | undefined;

  function tick(): void {
    current = now();
    listeners.forEach((listener) => {
      listener();
    });
  }

  return {
    subscribe(listener) {
      if (listeners.size === 0) {
        current = now();
        timer = setInterval(tick, intervalMs);
      }
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          clearInterval(timer);
          timer = undefined;
        }
      };
    },
    getNow() {
      // Nobody is ticking it: a read that is long after the last tick starts from the present.
      if (listeners.size === 0 && now() - current >= intervalMs) {
        current = now();
      }
      return current;
    },
  };
}
