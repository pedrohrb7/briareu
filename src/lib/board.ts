// The board's grouping rules (direction 2: four lanes, the empty ones hidden). Pure, and free of copy: the column titles are
// the component's.

import type { WorkerState } from "../bindings/WorkerState";
import type { WorkerView } from "../bindings/WorkerView";

export const BOARD_COLUMNS = ["queued", "running", "done", "problems"] as const;
export type BoardColumn = (typeof BOARD_COLUMNS)[number];
export type BoardColumns = Record<BoardColumn, WorkerView[]>;

/**
 * Running holds starting and running (and a worker blocked in a question, or an idle leader);
 * Done holds succeeded; Problems holds failed, cancelled and interrupted (and a dormant leader).
 */
export function boardColumnOf(state: WorkerState): BoardColumn {
  switch (state) {
    case "queued":
      return "queued";
    case "starting":
    case "running":
    case "waiting":
    case "idle":
      return "running";
    case "succeeded":
      return "done";
    case "failed":
    case "cancelled":
    case "interrupted":
    case "dormant":
      return "problems";
  }
}

/** The process is up (or coming up): the elapsed time ticks. */
export function isTicking(state: WorkerState): boolean {
  return state === "starting" || state === "running" || state === "waiting" || state === "idle";
}

/**
 * Cancelled, or interrupted by the app closing, while queued: no process, no worktree, no numbers.
 * `started_at` is set once the process runs, so a worker stopped in the instant between `starting`
 * and its process starting looks the same; its worktree, if one was made, is still empty.
 */
export function neverStarted(worker: WorkerView): boolean {
  return (worker.state === "cancelled" || worker.state === "interrupted") && worker.started_at === null;
}

/** Rule 17: a worker can be cancelled until it ends. */
export function isCancellable(state: WorkerState): boolean {
  return state === "queued" || isTicking(state);
}

/** Keeps the order of `workers` inside each column (callers pass them in task order). */
export function groupByColumn(workers: readonly WorkerView[]): BoardColumns {
  const columns: BoardColumns = {
    queued: [],
    running: [],
    done: [],
    problems: [],
  };
  for (const worker of workers) {
    columns[boardColumnOf(worker.state)].push(worker);
  }
  return columns;
}

/** Same workers (by identity) in the same columns: lets a selector keep its previous result. */
export function boardColumnsEqual(a: BoardColumns, b: BoardColumns): boolean {
  return BOARD_COLUMNS.every((column) => {
    const left = a[column];
    const right = b[column];
    return left.length === right.length && left.every((worker, index) => Object.is(worker, right[index]));
  });
}
