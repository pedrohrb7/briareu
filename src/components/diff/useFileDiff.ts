import { useEffect, useMemo, useRef, useState } from "react";

import type { ApiError } from "../../bindings/ApiError";
import { toApiCallError } from "../../lib/transport";

/** The loading state only shows after this long, so a quick answer does not flash (rule 48). */
export const LOADING_DELAY_MS = 150;

export type FileDiffState<T> =
  | { status: "idle" }
  /** `visible` turns true after `LOADING_DELAY_MS`. */
  | { status: "loading"; visible: boolean }
  | { status: "ready"; value: T }
  | { status: "error"; error: ApiError; expired: boolean };

interface Settled<T> {
  key: string;
  state: Extract<FileDiffState<T>, { status: "ready" | "error" }>;
}

export interface UseFileDiffOptions<T> {
  /** Reads one file; rejects with an `ApiCallError`. Called again for another path or view. */
  load: (path: string, wholeFile: boolean) => Promise<T>;
  /** The file to show, or `null` before one is selected. */
  path: string | null;
  wholeFile: boolean;
  /** Another value drops what was loaded (a refreshed preview has another token). */
  resetKey?: string;
}

/**
 * Loads the diff of one file with the states of rule 48. Results are kept for as long as the
 * component that calls it is mounted (so going back to a file is instant), never longer, and
 * dropped when `resetKey` changes. `retry` asks again after an error.
 */
export function useFileDiff<T>({ load, path, wholeFile, resetKey = "" }: UseFileDiffOptions<T>): {
  state: FileDiffState<T>;
  retry: () => void;
} {
  const [attempt, setAttempt] = useState(0);
  const [settled, setSettled] = useState<Settled<T> | null>(null);
  const [slowKey, setSlowKey] = useState<string | null>(null);
  // A new cache whenever the reset key changes.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const cache = useMemo(() => new Map<string, T>(), [resetKey]);

  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  });

  const cacheKey = path === null ? null : `${resetKey}\u0000${path}\u0000${wholeFile ? "whole" : "changes"}`;
  const requestKey = cacheKey === null ? null : `${cacheKey}\u0000${String(attempt)}`;
  const cached = cacheKey === null ? undefined : cache.get(cacheKey);

  useEffect(() => {
    if (path === null || cacheKey === null || requestKey === null || cache.has(cacheKey)) {
      return;
    }
    let active = true;
    const timer = setTimeout(() => {
      if (active) {
        setSlowKey(requestKey);
      }
    }, LOADING_DELAY_MS);
    loadRef
      .current(path, wholeFile)
      .then((value) => {
        if (active) {
          cache.set(cacheKey, value);
          setSettled({ key: requestKey, state: { status: "ready", value } });
        }
      })
      .catch((raw: unknown) => {
        if (active) {
          const error = toApiCallError(raw).error;
          setSettled({ key: requestKey, state: { status: "error", error, expired: error.code === "preview_expired" } });
        }
      });
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [path, wholeFile, cache, cacheKey, requestKey]);

  let state: FileDiffState<T>;
  if (path === null) {
    state = { status: "idle" };
  } else if (cached !== undefined) {
    state = { status: "ready", value: cached };
  } else if (settled !== null && settled.key === requestKey) {
    state = settled.state;
  } else {
    state = { status: "loading", visible: slowKey === requestKey };
  }

  return {
    state,
    retry: () => {
      setAttempt((value) => value + 1);
    },
  };
}
