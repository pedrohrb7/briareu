// Copy of the orchestration view: whole sentences, one place (src/CLAUDE.md).

import type { BoardColumn } from "../../lib/board";

export const COLUMN_TITLES: Record<BoardColumn, string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Succeeded",
  failed: "Failed",
  stopped: "Stopped",
};

export const COLUMN_EMPTY: Record<BoardColumn, string> = {
  queued: "No worker is waiting.",
  running: "No worker is running.",
  succeeded: "No worker has succeeded.",
  failed: "No worker has failed.",
  stopped: "No worker was cancelled or interrupted.",
};

export const BOARD_LABEL = "Workers by state";

/** A card with no step yet, while its process is up. */
export const NO_STEP_YET = "Waiting for the first step...";

/** Rule 20: commands outside the allowlist that needed approval were denied. */
export const DENIALS = {
  one: "{count} denial",
  other: "{count} denials",
} as const;

export const HEADER_LABELS = {
  baseCommit: "Base commit",
  repository: "Repository",
  tokens: "Tokens",
  cost: "Cost",
  allowedCommands: "Allowed commands",
} as const;

export const GOAL_SHOW_FULL = "Show full goal";
export const GOAL_SHOW_LESS = "Show less";

export const ALLOWLIST_EMPTY =
  "None. Workers can only run read-only commands such as git status.";
export const ALLOWLIST_FIXED = "Fixed for this orchestration.";

export const BYPASS_NOTICE_TITLE = "Bypass permissions is on";
export const BYPASS_NOTICE_TEXT =
  "Workers of this orchestration run every command and edit without asking for approval. Use it only in a repository you can reset.";

export const REPO_MISSING_TITLE = "Repository folder not found";
export const repoMissingText = (path: string): string =>
  `The repository at ${path} no longer exists or is no longer a git repository. Workers that are still running will fail; finished work stays visible.`;

/** "0123456 on main", or the bare hash when the base was a detached HEAD. */
export const baseCommitText = (sha: string, ref: string | null): string => (ref === null ? sha : `${sha} on ${ref}`);

export const PAGE_LOADING = "Loading orchestration...";
export const PAGE_ERROR = "Could not open this orchestration.";
export const PAGE_BACK = "Back to the list";
export const PAGE_NOT_FOUND = "Orchestration not found";
export const PAGE_NOT_FOUND_HELP = "It may have been removed from this data folder.";
export const BOARD_ERROR = "Could not load the workers.";
export const BOARD_RETRY = "Retry";
