import type { WorkerState } from "../bindings/WorkerState";

/** The label of each worker state, as the badge and the screen readers say it. */
export const STATE_LABELS: Record<WorkerState, string> = {
  queued: "Queued",
  starting: "Starting",
  running: "Running",
  succeeded: "Succeeded",
  failed: "Failed",
  cancelled: "Cancelled",
  interrupted: "Interrupted",
  waiting: "Waiting",
  idle: "Idle",
  dormant: "Dormant",
};
