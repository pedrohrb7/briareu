// Copy of the orchestration view: whole sentences, one place (src/CLAUDE.md).

import type { BoardColumn } from "../../lib/board";
import { formatPlural, joinFacts, oneLine } from "../../lib/format";

export const COLUMN_TITLES: Record<BoardColumn, string> = {
  queued: "Queued",
  running: "Running",
  done: "Done",
  problems: "Problems",
};

export const BOARD_LABEL = "Workers by state";

export const BOARD_LABEL_VIEW = "Board";

/** The lane titles of a manual orchestration: nothing is accepted there, so a finished worker is "Finished". */
export const MANUAL_COLUMN_TITLES: Record<BoardColumn, string> = {
  queued: "Queued",
  running: "Running",
  done: "Finished",
  problems: "Problems",
};

/** The board has no workers to group yet. */
export const BOARD_EMPTY = "No workers yet.";

/** A leader orchestration before its first plan is approved: there are no subtasks to show. */
export const BOARD_EMPTY_LEADER = "No subtasks yet.";

/** The quiet line in the board toolbar: how many run at a time, and the totals by lane. */
export const boardSummary = (concurrency: string, queued: string, running: string, finished: string): string =>
  joinFacts([`${concurrency} at a time`, `${queued} queued`, `${running} running`, `${finished} finished`]);

/** The words of a card (the prototype's state words, lower case). */
export const CARD_QUEUED = "queued";
export const CARD_STARTING = "starting";
export const CARD_RUNNING = "running";
export const CARD_FINISHED = "finished";
/** The quiet mark of a finished manual worker whose result is in the user's folder (manual.html). */
export const CARD_APPLIED = "Applied";
/** The card's accessible name says where a finished manual worker's result is. */
export const CARD_NOT_IN_FOLDER = "not in your folder";
export const CARD_IN_FOLDER = "applied to your folder";
/** The button of a finished manual worker's card and panel (rule 18). */
export const APPLY_THIS_RESULT = "Apply this result";
/** The accessible name of a card's Apply button: the visible words come first, then which result. */
export const applyResultOf = (ref: string, title: string): string =>
  `${APPLY_THIS_RESULT}, ${ref === "" ? title : `${ref} ${title}`}`;
export const CARD_SUCCEEDED = "succeeded";
export const CARD_ACCEPTED = "accepted";
export const CARD_CONFLICT = "conflict";
export const CARD_FAILED = "failed";
export const CARD_CANCELLED = "cancelled";
export const CARD_INTERRUPTED = "interrupted";
export const CARD_WAITING_YOU = "waiting for your answer";
export const CARD_WAITING_LEADER = "waiting for the leader";
/** A subtask a pending plan version changes does not start until the user decides (rule 25). */
export const cardHeld = (version: string): string => `held until plan v${version} is decided`;
export const queuedAt = (concurrency: string): string => `queued, ${concurrency} at a time`;
export const blockedBy = (refsList: string): string => `blocked by ${refsList}`;

/** Rule 20: commands outside the allowlist that needed approval were denied. */
export const deniedText = (count: number): string =>
  formatPlural(count, { one: "denied a command", other: "denied {count} commands" });

/** The card of a worker that is not ticking and never ended (interrupted): no elapsed time to give. */
export const NO_ELAPSED = "-";
/** The words screen readers get in front of the time and the cost the eye reads as bare figures. */
export const ELAPSED_LABEL = "Elapsed:";
export const COST_LABEL = "Cost:";
/** The tooltip of a card's cost while the worker's cost is not final. */
export const CARD_COST_ESTIMATE = "An estimate: the provider has not reported its final cost yet.";

export const HEADER_LABELS = {
  baseCommit: "Base commit",
  branch: "Orchestration branch",
  tokens: "tokens",
} as const;

export const MODE_LABELS = { manual: "manual", leader: "leader" } as const;

/** The quiet line of a manual orchestration, after the base commit. */
export const MANUAL_META = ["every worker starts from the base commit", "results reach your folder when you apply them"] as const;

export const planVersionText = (version: string): string => `plan v${version}`;

export const SPENT_LABEL = "spent";
/** The tooltip of a cost that is not final (rule 13): the figure itself is drawn plain, as the prototype does. */
export const COST_ESTIMATE_TITLE = "An estimate: the provider has not reported its final cost yet.";
export const COST_PARTIAL_TITLE = "A lower bound: the cost of some work is unknown.";
export const COST_ESTIMATE_PARTIAL_TITLE = "An estimate and a lower bound: some costs are not final and some are unknown.";

export const MORE_LABEL = "More";
export const CANCEL_ORCHESTRATION = "Cancel orchestration";
export const CANCEL_KEEP = "Keep going";
export const CANCEL_ORCHESTRATION_FAILED = "Could not cancel the orchestration.";
/** The title names the goal as one short line: a long or multi-line goal would fill the dialog. */
const CANCEL_TITLE_GOAL_MAX = 48;
export const cancelOrchestrationTitle = (goal: string): string => `Cancel "${oneLine(goal, CANCEL_TITLE_GOAL_MAX)}"?`;
/**
 * dialogs.html, with what stays told as the core does it: cancelling stops the leader and the
 * workers still running (counted) and keeps every branch and worktree (rule 36).
 */
export const cancelOrchestrationText = (workers: number): string =>
  workers === 0
    ? "The leader stops. The branches and worktrees keep the work done so far. This cannot be undone."
    : formatPlural(workers, {
        one: "The leader and {count} worker stop. The branches and worktrees keep the work done so far. This cannot be undone.",
        other: "The leader and {count} workers stop. The branches and worktrees keep the work done so far. This cannot be undone.",
      });

export const ACTIVITY_OPEN = "Leader activity";

export const BYPASS_NOTICE_TITLE = "Bypass permissions is on";
export const BYPASS_NOTICE_TEXT =
  "Workers of this orchestration run every command and edit without asking for approval. Use it only in a repository you can reset.";

/** The header notice of an orchestration where a role loads the user's configuration; its sentence is `configSentence`. */
export const CONFIG_NOTICE_TITLE = "This orchestration loads your configuration";

export const REPO_MISSING_TITLE = "Repository folder not found";
export const repoMissingText = (path: string): string =>
  `The repository at ${path} no longer exists or is no longer a git repository. Workers that are still running will fail; finished work stays visible.`;

export const PAGE_LOADING = "Loading orchestration...";
export const PAGE_ERROR = "Could not open this orchestration.";
export const PAGE_BACK = "Back to the list";
export const PAGE_NOT_FOUND = "Orchestration not found";
export const PAGE_NOT_FOUND_HELP = "It may have been removed from this data folder.";
export const BOARD_ERROR = "Could not load the workers.";
export const BOARD_RETRY = "Retry";

/** Beside the base commit when it is the first commit Briareu made at the user's request (plan rule 76). */
export const FIRST_COMMIT_NOTE = "(your first commit, made with Briareu)";
