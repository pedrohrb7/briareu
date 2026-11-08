// Copy shared by the board and the worker panel. Whole sentences, one place, so it can be
// translated later (src/CLAUDE.md). Numbers in the text come from lib/format.ts.

import type { CancelledBy } from "../../bindings/CancelledBy";
import type { WorkerFailureReason } from "../../bindings/WorkerFailureReason";
import type { WorkerHint } from "../../bindings/WorkerHint";

/** The provider ids of the core, in words. An unknown id is shown as it is. */
const PROVIDER_LABELS: Record<string, string> = {
  claude_code: "Claude Code",
};

export function providerLabel(provider: string): string {
  return PROVIDER_LABELS[provider] ?? provider;
}

export const DEFAULT_MODEL_LABEL = "Default model";

/** Why a worker failed, in words (rule 11). The core's own message goes next to it where there is room. */
export const FAILURE_TEXT: Record<WorkerFailureReason, string> = {
  cli_not_found: "Claude Code was not found on this computer.",
  spawn_failed: "The worker process could not be started.",
  worktree_exists: "A worktree already exists at this path, so the worker did not start.",
  branch_exists: "The branch already exists, so the worker did not start.",
  worktree_failed: "The worktree could not be created.",
  repo_missing: "The repository folder is missing.",
  killed_by_signal: "The process was stopped by a signal from outside the app.",
  exit_nonzero: "The process exited with an error.",
  no_result: "The process ended without reporting a result.",
  result_error: "The agent reported an error.",
  internal: "Orquestra hit an internal error while running this worker.",
  commit_failed: "The changes the worker left behind could not be committed.",
  session_ended: "The leader process ended on its own.",
};

/** Who cancelled a worker (phase 2a), in words. */
export const CANCEL_TEXT: Record<CancelledBy, string> = {
  user: "You cancelled it.",
  leader: "The leader cancelled it.",
  replan: "A replan removed it.",
  orchestration: "The orchestration was cancelled.",
};

/** Rule 19: the app closed while the worker was queued or running. */
export const INTERRUPTED_TEXT = "The app closed before this worker finished.";

/** A queued worker has no time, tokens or cost yet. */
export const WAITING_FOR_SLOT = "Waiting for a free slot.";
/** A worker cancelled while it waited: it never ran, so it has no time, tokens, cost or worktree. */
export const CANCELLED_BEFORE_START = "Cancelled before it started.";
export const INTERRUPTED_BEFORE_START = "The app closed before this worker started.";

/** Why an interrupted worker stopped: before or after its process started. */
export function interruptedText(neverStarted: boolean): string {
  return neverStarted ? INTERRUPTED_BEFORE_START : INTERRUPTED_TEXT;
}
/** A worker that ended or runs with nothing reported (it failed before its first message). */
export const NO_USAGE = "No usage reported";

export const BYPASS_LABEL = "Bypass permissions";

export function hintText(hint: WorkerHint): string {
  switch (hint.kind) {
    case "install_cli":
      return "Install Claude Code and make sure the claude command is on your PATH, then run the task again.";
    case "log_in":
      return "Claude Code stopped before its session started, which usually means it is not signed in. Run claude in a terminal once and sign in, then run the task again. If it is signed in, the stderr lines in Events say what went wrong.";
    case "may_still_be_running":
      return `A process from an earlier run may still be running (process id ${String(hint.pid)}). Check your system's process list before starting it again.`;
  }
}

// --- Worker panel -------------------------------------------------------------------------

export const PANEL_CLOSE = "Close worker panel";
export const PANEL_NOT_FOUND = "This worker is not available.";
export const WORKTREE_LABEL = "Worktree";
export const BRANCH_LABEL = "Branch";
export const MODEL_LABEL = "Model";
export const PROVIDER_LABEL = "Provider";
export const COPY_WORKTREE = "Copy worktree path";
export const COPY_BRANCH = "Copy branch name";

export const TAB_LIST_LABEL = "Worker details";
export const TAB_EVENTS = "Events";
export const TAB_RAW = "Raw";
export const TAB_FILES = "Files";

export const CANCEL_WORKER = "Cancel worker";
export const CANCELLING = "Cancelling...";
export const CANCEL_DIALOG_TITLE = "Cancel this worker?";
export const CANCEL_DIALOG_KEEP = "Keep it";
export const cancelDialogText = (active: boolean): string =>
  active
    ? "It stops now and cannot be resumed. Its worktree and branch are kept, so you can look at what it did."
    : "It will never start. Nothing is created for it.";
export const CANCEL_ALREADY_ENDED = "This worker had already ended.";
export const CANCEL_FAILED = "Could not cancel the worker.";

export const exitText = (code: number | null, signal: number | null): string | null => {
  if (code !== null) {
    return `Exit code ${String(code)}`;
  }
  return signal === null ? null : `Stopped by signal ${String(signal)}`;
};

// Denials (rule 20)
export const DENIALS_TITLE = "Denied by the permission rules";
export const DENIALS_HELP =
  "These needed approval, so they were denied and the worker went on. To allow one, add it to the allowlist of a next run.";

// States of the tabs
export const EVENTS_LABEL = "Events";
export const RAW_LABEL = "Raw lines";
export const LOADING_EVENTS = "Loading events...";
export const LOADING_RAW = "Loading raw lines...";
export const RETRY = "Retry";
export const EVENTS_ERROR = "Could not load the events.";
export const RAW_ERROR = "Could not load the raw lines.";
export const emptyEvents = (active: "queued" | "running" | "ended"): string => {
  switch (active) {
    case "queued":
      return "This worker has not started yet. Events appear here once it does.";
    case "running":
      return "Waiting for the first event...";
    case "ended":
      return "This worker recorded no events.";
  }
};
export const EMPTY_RAW = "No output lines yet.";
export const JUMP_TO_LATEST = "Jump to latest";
export const SHOW_FULL = "Show full";

// Raw lines
export const INVALID_UTF8 = "Invalid UTF-8";
export const rawLineNumber = (seq: string): string => `Line ${seq}`;

// Changed files (rule 16)
export const FILES_LABEL = "Changed files";
export const FILES_WHEN_ENDED = "Available when the worker ends.";
export const FILES_EMPTY = "This worker changed no files.";
export const FILES_NOT_RECORDED = "The list of changed files was not recorded for this worker.";
export const FILES_BASIS = "Compared with the base commit, including uncommitted changes.";
export const FILE_STATUS = {
  added: { letter: "A", word: "Added" },
  modified: { letter: "M", word: "Modified" },
  deleted: { letter: "D", word: "Deleted" },
  type_changed: { letter: "T", word: "Type changed" },
} as const;

// Full entry dialog
export const FULL_ENTRY_TITLE = "Full entry";
export const FULL_RAW_TITLE = "Full raw line";
export const FULL_LOADING = "Loading the full text...";
export const FULL_ERROR = "Could not load the full text.";
export const FULL_CLOSE = "Close";
export const FULL_COPY = "Copy full text";
export const FULL_STORED_CUT = "The stored line itself was cut at the size limit, so this is all that exists.";
export const fullEntryMeta = (time: string, seq: string): string => `Entry ${seq} at ${time}`;
export const fullRawMeta = (seq: string, bytes: string): string => `Raw line ${seq}, ${bytes}`;
