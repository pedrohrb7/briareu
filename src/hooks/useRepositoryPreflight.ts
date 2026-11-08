import { useEffect, useState } from "react";

import type { ApiError } from "../bindings/ApiError";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { toApiCallError } from "../lib/transport";
import { useAppStoreApi } from "./useAppStore";

export type Preflight =
  | { status: "idle" }
  | { status: "checking" }
  | { status: "ok"; repository: RepoPreflight }
  | { status: "refused"; error: ApiError };

type Settled = { path: string } & ({ status: "ok"; repository: RepoPreflight } | { status: "refused"; error: ApiError });

/**
 * Checks the repository the user typed (rule 2) once they pause for `delayMs`. A result for an
 * older path is never shown: the status is derived from the path, not synchronised to it.
 */
export function useRepositoryPreflight(path: string, delayMs: number): Preflight {
  const store = useAppStoreApi();
  const [settled, setSettled] = useState<Settled | null>(null);
  const trimmed = path.trim();

  useEffect(() => {
    if (trimmed === "") {
      return;
    }
    let current = true;
    const timer = setTimeout(() => {
      store.preflightRepository(trimmed).then(
        (repository) => {
          if (current) {
            setSettled({ path: trimmed, status: "ok", repository });
          }
        },
        (raw: unknown) => {
          if (current) {
            setSettled({ path: trimmed, status: "refused", error: toApiCallError(raw).error });
          }
        },
      );
    }, delayMs);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [store, trimmed, delayMs]);

  if (trimmed === "") {
    return { status: "idle" };
  }
  if (settled?.path === trimmed) {
    return settled.status === "ok"
      ? { status: "ok", repository: settled.repository }
      : { status: "refused", error: settled.error };
  }
  return { status: "checking" };
}
