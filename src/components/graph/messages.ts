// Copy of the delegation graph (running.html): whole sentences, one place (src/CLAUDE.md).

import type { WorkerState } from "../../bindings/WorkerState";

export const GRAPH_LABEL = "Delegation graph";
export const GRAPH_EMPTY = "No subtasks yet.";
export const GRAPH_PENDING = "The plan waiting for your approval, drawn until you approve it.";
export const LEADER_TITLE = "Leader";
export const leaderLabel = (state: string): string => `Leader, ${state}`;

/** The leader's state in the node's quiet line; a dormant leader reads as paused (design review). */
export const LEADER_STATE_WORDS: Record<WorkerState, string> = {
  queued: "queued",
  starting: "starting",
  running: "running",
  succeeded: "done",
  failed: "stopped",
  cancelled: "cancelled",
  interrupted: "interrupted",
  waiting: "waiting",
  idle: "idle",
  dormant: "paused",
};

/** The views row's summary of the graph: "1 accepted · 1 running · 1 waiting · 1 blocked". */
export const COUNT_WORDS = {
  accepted: "accepted",
  succeeded: "succeeded",
  running: "running",
  waiting: "waiting",
  queued: "queued",
  blocked: "blocked",
  failed: "failed",
  stopped: "stopped",
} as const;
export const countText = (count: string, words: string): string => `${count} ${words}`;
