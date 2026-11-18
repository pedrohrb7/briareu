// Copy of the orchestration list and the stage words, whole sentences, one place (src/CLAUDE.md).

import type { ConfigSources } from "../../bindings/ConfigSources";
import type { OrchestrationStage } from "../../bindings/OrchestrationStage";

/** The stage in the header (`words`) and in the lists (`listWords`, lower case). */
export const STAGE_WORDS: Record<OrchestrationStage, { words: string; listWords: string }> = {
  planning: { words: "Planning", listWords: "planning" },
  awaiting_approval: { words: "Plan to approve", listWords: "plan to approve" },
  running: { words: "Running", listWords: "running" },
  reviewing: { words: "Checking the result", listWords: "checking the result" },
  awaiting_review: { words: "Result to review", listWords: "result to review" },
  completed: { words: "Completed", listWords: "completed" },
  cancelled: { words: "Cancelled", listWords: "cancelled" },
  leader_stopped: { words: "Leader stopped", listWords: "leader stopped" },
  interrupted: { words: "Interrupted", listWords: "interrupted" },
};

/** A manual orchestration only runs or has finished. */
export const MANUAL_WORDS = {
  running: { words: "Running", listWords: "running" },
  finished: { words: "Finished", listWords: "finished" },
} as const;

export const LIST_MERGED = "merged";
export const LIST_QUESTION_WAITING = "question waiting";

export const LIST_HEADING = "Orchestrations";
export const LIST_NONE = "None yet";
export const LIST_LOADING = "Loading orchestrations";
export const LIST_LOAD_ERROR = "Could not load orchestrations.";
export const LIST_RETRY = "Try again";

/** The sidebar row says in words what its dot and count draw. */
export const rowState = (state: string): string => `Status: ${state}.`;
export const ROW_NEEDS = { one: "{count} item needs you.", other: "{count} items need you." } as const;
export const ROW_NOT_MERGED = "not merged";
export const ROW_REPO_MISSING = "The repository is missing.";

/**
 * Which roles load the user's configuration, as one whole sentence (agent configuration rule 20);
 * `null` when none does. A manual orchestration has no leader, so it has one sentence of its own.
 */
export function configSentence(config: ConfigSources): string | null {
  const workers = config.workers === "mine";
  if (config.leader === null) {
    return workers ? "Workers: your configuration" : null;
  }
  if (config.leader === "mine") {
    return workers ? "Leader: your configuration \u00b7 Workers: your configuration" : "Leader: your configuration \u00b7 Workers: isolated";
  }
  return workers ? "Leader: isolated \u00b7 Workers: your configuration" : null;
}
