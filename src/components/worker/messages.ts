// Copy shared by the board and the worker panel. Whole sentences, one place, so it can be
// translated later (src/CLAUDE.md). Numbers in the text come from lib/format.ts.

import type { CancelledBy } from "../../bindings/CancelledBy";
import type { WorkerState } from "../../bindings/WorkerState";
import { formatList, formatNumber, formatPlural, joinFacts } from "../../lib/format";
import type { WorkerFailureReason } from "../../bindings/WorkerFailureReason";
import type { WorkerHint } from "../../bindings/WorkerHint";

/** The provider ids of the core, in words. An unknown id is shown as it is. */
const PROVIDER_LABELS: Record<string, string> = {
  claude_code: "Claude Code",
};

export function providerLabel(provider: string): string {
  return PROVIDER_LABELS[provider] ?? provider;
}

/** The state in lower case, for the sentence-like lines of the panel and the log. */
export const STATE_WORDS: Record<WorkerState, string> = {
  queued: "queued",
  starting: "starting",
  running: "running",
  succeeded: "succeeded",
  failed: "failed",
  cancelled: "cancelled",
  interrupted: "interrupted",
  waiting: "waiting",
  idle: "idle",
  dormant: "dormant",
};

/** The log's line for a state change: "Now failed.". */
export const nowState = (state: WorkerState): string => `Now ${STATE_WORDS[state]}.`;

/** The inspector's Model row for a worker whose model was never set (the cards leave the model out). */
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
  internal: "Briareu hit an internal error while running this worker.",
  commit_failed: "The changes the worker left behind could not be committed.",
  session_ended: "The leader process ended on its own.",
  guard_bypassed: "A git command ran without going through Briareu's check, so the worker was stopped.",
  sandbox_unavailable: "The sandbox for permission-free workers could not start, so the worker was stopped.",
  cli_too_old: "The installed Claude Code is too old to run workers safely. Update it and start again.",
};

/** Who cancelled a worker (phase 2a), in words. */
export const CANCEL_TEXT: Record<CancelledBy, string> = {
  user: "You cancelled it.",
  leader: "The leader cancelled it.",
  replan: "A replan removed it.",
  orchestration: "The orchestration was cancelled.",
};

/** The same, with the reason that was given: one sentence each. */
const CANCEL_TEXT_WITH_MESSAGE: Record<CancelledBy, (message: string) => string> = {
  user: (message) => `You cancelled it. ${message}`,
  leader: (message) => `The leader cancelled it. ${message}`,
  replan: (message) => `A replan removed it. ${message}`,
  orchestration: (message) => `The orchestration was cancelled. ${message}`,
};

/** Who cancelled a worker, with the reason when there is one. */
export function cancelledText(by: CancelledBy, message: string | null): string {
  return message === null ? CANCEL_TEXT[by] : CANCEL_TEXT_WITH_MESSAGE[by](message);
}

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
export const ATTEMPT_LABEL = "Attempt";
/** The leader's inspector counts its runs: a restarted or resumed leader is a new run. */
export const RUNS_LABEL = "Runs";
export const STARTED_FROM_LABEL = "Started from";
export const TOKENS_LABEL = "Tokens";
export const COST_LABEL = "Cost";
export const THE_BASE_COMMIT = "the base commit";
export const withDependencies = (refs: readonly string[]): string => `with ${formatList(refs)}`;
export const WAITING_YOU = "waiting for your answer";
export const WAITING_LEADER = "waiting for the leader";
/** A state line with the time that goes with it: "waiting for your answer . 3 min". */
export const withTime = (words: string, time: string): string => joinFacts([words, time]);
/** The link of a question the leader forwarded: the answer is asked for in Needs you, above. */
export const ANSWER_ABOVE = "Answer above";
export const DENIED_LIST_LABEL = "Denied commands";
export const deniedHeading = (count: number): string =>
  formatPlural(count, { one: "denied a command", other: "denied {count} commands" });
/** Why a command was denied and what to do, with the orchestration's list in it (rule 20). */
export const deniedExplanation = (count: number, list: readonly string[]): string =>
  list.length === 0
    ? formatPlural(count, {
        one: "This orchestration has no allowed commands, so it was denied and the worker went on without it. The list cannot change while workers run; add it for your next run.",
        other: "This orchestration has no allowed commands, so they were denied and the worker went on without them. The list cannot change while workers run; add them for your next run.",
      })
    : formatPlural(count, {
        one: `It is not on this orchestration's list (${list.join(", ")}), so it was denied and the worker went on without it. The list cannot change while workers run; add it for your next run.`,
        other: `They are not on this orchestration's list (${list.join(", ")}), so they were denied and the worker went on without them. The list cannot change while workers run; add them for your next run.`,
      });
export const BRANCH_LABEL = "Branch";
export const MODEL_LABEL = "Model";
export const PROVIDER_LABEL = "Provider";
export const COPY_WORKTREE = "Copy worktree path";
export const COPY_BRANCH = "Copy branch name";
/** Next to the worktree path while the worktree exists (rule 23). */
export const OPEN_FOLDER = "Open folder";

// A manual worker's result and the user's folder (rules 18 and 19)
/** Under the state of a finished manual worker whose result is not in the folder. */
export const notInFolder = (files: number | null): string =>
  files === null
    ? "Not in your folder yet. Applying adds this result as uncommitted changes, combined with what you have there."
    : formatPlural(files, {
        one: "Not in your folder yet. Applying adds {count} file as uncommitted changes, combined with what you have there.",
        other: "Not in your folder yet. Applying adds {count} files as uncommitted changes, combined with what you have there.",
      });
/** What the state line says instead of the time once the result is in the folder (manual.html). */
export const appliedLine = (time: string | null): string => (time === null ? "applied" : `applied at ${time}`);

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

// The orchestrator's records about the user's folder and the git commands (spec Design 7 and 10).
export const applyPrepared = (files: number): string =>
  formatPlural(files, { one: "Apply prepared: {count} file", other: "Apply prepared: {count} files" });
export const applied = (changed: number, withMarkers: number): string =>
  withMarkers > 0
    ? `${formatPlural(changed, { one: "Applied to your folder: {count} file changed", other: "Applied to your folder: {count} files changed" })}, ${formatNumber(withMarkers)} with conflict markers`
    : formatPlural(changed, { one: "Applied to your folder: {count} file changed", other: "Applied to your folder: {count} files changed" });
export const applyRolledBack = (message: string): string => `Apply rolled back: ${message}`;
export const UNDO_STARTED = "Undo started";
export const undone = (restored: number, left: number): string =>
  left > 0
    ? `${formatPlural(restored, { one: "Undone: {count} file restored", other: "Undone: {count} files restored" })}, ${formatNumber(left)} left as they are`
    : formatPlural(restored, { one: "Undone: {count} file restored", other: "Undone: {count} files restored" });
export const NOTICE_DISMISSED = "Notice dismissed";
export const GIT_REFUSED = "Git command refused";
export const GIT_REMOTE = "Git command allowed";
export const GUARD_BYPASSED = "A git command ran without Briareu's check";
export const repositoryChanged = (changes: number): string =>
  formatPlural(changes, { one: "Repository changed: {count} change", other: "Repository changed: {count} changes" });
export const REPOSITORY_UNCHECKED = "Repository not checked";
