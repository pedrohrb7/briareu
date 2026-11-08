// The board's grouping rules (direction 2: four lanes, the empty ones hidden). Pure, and free of copy: the column titles are
// the component's.

import type { SubtaskView } from "../bindings/SubtaskView";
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

// --- Leader mode: one card per subtask of the current plan -----------------------------------

/** What a subtask card shows as its state: the subtask's status refined by its latest worker. */
export type CardState =
  | "blocked"
  | "ready"
  | "queued"
  | "starting"
  | "running"
  | "waiting"
  | "succeeded"
  | "accepted"
  | "conflict"
  | "failed"
  | "cancelled"
  | "interrupted";

export interface SubtaskCard {
  subtask: SubtaskView;
  /** The latest attempt; `null` before the first one (or while its row is not held). */
  worker: WorkerView | null;
  state: CardState;
  column: BoardColumn;
}

/**
 * Planned/ready/queued are Queued (a planned one is `blocked`, with `blocked_by`); starting,
 * running and waiting are Running; succeeded and accepted are Done (accepted carries a badge);
 * failed, conflict, cancelled and interrupted are Problems, as in direction 2's four lanes.
 */
export function cardStateOf(subtask: SubtaskView, worker: WorkerView | null): CardState {
  switch (subtask.status) {
    case "planned":
      return "blocked";
    case "ready":
      return "ready";
    case "active":
      switch (worker?.state) {
        case "starting":
        case "running":
        case "waiting":
          return worker.state;
        case "idle":
          return "running";
        default:
          return "queued";
      }
    case "succeeded":
    case "accepted":
    case "conflict":
    case "failed":
    case "cancelled":
    case "interrupted":
      return subtask.status;
    case "removed":
      return "cancelled";
  }
}

export function columnOfCard(state: CardState): BoardColumn {
  switch (state) {
    case "blocked":
    case "ready":
    case "queued":
      return "queued";
    case "starting":
    case "running":
    case "waiting":
      return "running";
    case "succeeded":
    case "accepted":
      return "done";
    case "conflict":
    case "failed":
    case "cancelled":
    case "interrupted":
      return "problems";
  }
}

export function subtaskCard(subtask: SubtaskView, worker: WorkerView | null): SubtaskCard {
  const state = cardStateOf(subtask, worker);
  return { subtask, worker, state, column: columnOfCard(state) };
}

export type SubtaskColumns = Record<BoardColumn, SubtaskCard[]>;

/** Keeps the order of `cards` (plan order) inside each lane. */
export function groupCards(cards: readonly SubtaskCard[]): SubtaskColumns {
  const columns: SubtaskColumns = { queued: [], running: [], done: [], problems: [] };
  for (const card of cards) {
    columns[card.column].push(card);
  }
  return columns;
}

/** Same cards by their rows' identity: lets a selector keep its previous result. */
export function cardsEqual(a: readonly SubtaskCard[], b: readonly SubtaskCard[]): boolean {
  return (
    a.length === b.length &&
    a.every((card, index) => {
      const other = b[index];
      return other !== undefined && card.subtask === other.subtask && card.worker === other.worker;
    })
  );
}
