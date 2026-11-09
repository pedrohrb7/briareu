import { useCallback, useMemo, useState } from "react";

import type { PlanVersionView } from "../../bindings/PlanVersionView";
import { DEFAULT_PROVIDER } from "../../lib/validation";
import { applyAction, countEdits, rowsOf, type DraftRow, type RowAction } from "./draft";

/**
 * Another version replaced the one the user was editing, and the edits were dropped. The core takes
 * no new proposal while one waits, so this follows a decision made elsewhere (another window, the
 * CLI); a decision made here settles the draft first and leaves no notice.
 */
export interface NewerVersion {
  from: number;
  to: number;
}

interface DraftState {
  /** The version under review; `null` while none is pending. */
  version: number | null;
  /** The rows once the user edited something; `null` before, when the version's own rows show. */
  rows: DraftRow[] | null;
  /** The version's rows as they were at the first edit, to count the edits against. */
  base: DraftRow[] | null;
  /** The key of the row in edit mode. */
  editing: string | null;
  /** Counts the rows the user added, so that every one gets a key of its own. */
  created: number;
  newer: NewerVersion | null;
}

const fresh = (version: number | null, newer: NewerVersion | null = null): DraftState => ({
  version,
  rows: null,
  base: null,
  editing: null,
  created: 0,
  newer,
});

export interface PlanDraft {
  /** The rows the table shows. */
  rows: readonly DraftRow[];
  /** The version's rows, before any edit. */
  base: readonly DraftRow[];
  editing: string | null;
  /** How many edits the user made on top of the proposal. */
  edits: number;
  newer: NewerVersion | null;
  apply: (action: RowAction) => void;
  /** Adds a row and opens it. */
  add: () => void;
  open: (key: string) => void;
  done: () => void;
  dismissNewer: () => void;
  /** Drops the edits once the user approved or sent feedback from this view: they are not lost. */
  settle: () => void;
}

const NO_ROWS: DraftRow[] = [];

/**
 * The user's edits to the pending plan version, kept above the view so that stepping away to look at
 * the board does not lose them. A different version replaces the draft, with a notice only when it
 * drops edits; once nothing is pending the draft is empty again.
 */
export function usePlanDraft(plan: PlanVersionView | null): PlanDraft {
  const [state, setState] = useState<DraftState>(() => fresh(plan?.version ?? null));
  const version = plan?.version ?? null;

  if (version !== state.version) {
    // Adjusting state while rendering: the draft belongs to one version.
    const lostEdits = state.rows !== null && state.base !== null && countEdits(state.base, state.rows) > 0;
    setState(fresh(version, lostEdits && state.version !== null && version !== null ? { from: state.version, to: version } : null));
  }

  const own = useMemo(() => (plan === null ? NO_ROWS : rowsOf(plan)), [plan]);
  const rows = state.rows ?? own;
  const base = state.base ?? own;
  const edits = state.rows === null ? 0 : countEdits(base, rows);

  const apply = useCallback(
    (action: RowAction) => {
      setState((current) => {
        const from = current.rows ?? own;
        return { ...current, base: current.base ?? own, rows: applyAction(from, action) };
      });
    },
    [own],
  );

  const add = useCallback(() => {
    setState((current) => {
      const key = `new-${String(current.created + 1)}`;
      const from = current.rows ?? own;
      const provider = from.at(-1)?.provider ?? DEFAULT_PROVIDER;
      return {
        ...current,
        base: current.base ?? own,
        rows: applyAction(from, { type: "add", key, provider }),
        editing: key,
        created: current.created + 1,
      };
    });
  }, [own]);

  const open = useCallback((key: string) => {
    setState((current) => ({ ...current, editing: key }));
  }, []);
  const done = useCallback(() => {
    setState((current) => ({ ...current, editing: null }));
  }, []);
  const dismissNewer = useCallback(() => {
    setState((current) => ({ ...current, newer: null }));
  }, []);
  const settle = useCallback(() => {
    setState((current) => fresh(current.version));
  }, []);

  return { rows, base, editing: state.editing, edits, newer: state.newer, apply, add, open, done, dismissNewer, settle };
}
