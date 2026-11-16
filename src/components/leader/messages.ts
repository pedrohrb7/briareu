// Copy of the leader's part of the orchestration view: whole sentences, one place (src/CLAUDE.md).

import { formatPlural } from "../../lib/format";

// --- Needs you -------------------------------------------------------------------------------
export const NEEDS_LABEL = "Needs you";
export const needsMore = (count: string): string => `and ${count} more`;
export const LEADER_STOPPED = "The leader stopped";
export const LEADER_STOPPED_TEXT = "running workers continue, nothing new starts";
export const LEADER_INTERRUPTED = "Interrupted";
export const LEADER_INTERRUPTED_TEXT = "when the app closed";
export const ACTION_RESTART = "Restart leader";
export const ACTION_RESUME = "Resume";
export const RESTART_FAILED = "Could not bring the leader back.";
export const PLAN_TITLE = "Plan to approve";
export const REPLAN_TITLE = "Change to approve";
export const planText = (version: string): string => `plan v${version}`;
export const ACTION_REVIEW = "Review";
export const THE_LEADER = "The leader";
export const askText = (question: string): string => `asks: ${question}`;
export const QUESTION_UNKNOWN = "has a question";
export const ACTION_ANSWER = "Answer";
export const SUMMARY_TITLE = "Result to approve";
export const summaryText = (round: string): string => `round ${round}`;

// --- Needs you, one item open (running.html, states.html) -------------------------------------
/** "Export button asks, through the leader": the worker's subtask names the forwarded question. */
export const askedThroughLeader = "asks, through the leader";
export const ASKS = "asks";
export const waitingFor = (span: string): string => `waiting ${span}`;
/** "Leader suggests: ...": a forwarded question; the leader's own question says "Suggests: ...". */
export const LEADER_SUGGESTS = "Leader suggests:";
export const SUGGESTS = "Suggests:";
export const USE_SUGGESTION = "Use suggestion";
/** The worker's own words, when the leader put the question differently. */
export const originalQuestion = (title: string): string => `${title} asked the leader:`;
export const ANSWER_LABEL = "Your answer";
export const ANSWER_PLACEHOLDER = "Your answer";
export const ANSWER_SEND = "Send";
export const ANSWER_EMPTY = "Write an answer first.";
export const answerTooLong = (limit: string): string => `The answer is too long: at most ${limit} characters.`;
export const ANSWER_FAILED = "Could not send the answer.";
export const LEADER_STOPPED_REASON_LOG_IN = "Claude Code is probably not signed in. Run claude in a terminal once and sign in.";
export const LEADER_STOPPED_REASON_INSTALL = "Claude Code was not found. Install it, then restart the leader.";
export const LEADER_STOPPED_AFTER = "Running workers continue; nothing new starts until the leader is back.";
export const LEADER_ACTIVITY = "Leader activity";
export const interruptedRunning = (refs: string): string => `${refs} were running`;
export const interruptedRunningOne = (ref: string): string => `${ref} was running`;
export const INTERRUPTED_TEXT = "Their work so far stays on their branches. Resume brings the leader back to propose running them again; nothing starts until you approve.";
export const INTERRUPTED_TEXT_IDLE = "Resume brings the leader back where it stopped; nothing starts until you approve.";

// --- Final summary (summary.html) ------------------------------------------------------------
export const SUMMARY_HEADING = "The leader's summary";
export const summaryRound = (round: string): string => `round ${round}`;
export const VERDICT_WORDS = {
  ready: "Ready to apply",
  ready_with_issues: "Ready, with known issues",
  not_ready: "Not ready to apply",
} as const;
export const VERDICT_NONE = "The leader's recommendation";
export const SUMMARY_DID = "What each subtask did";
export const SUMMARY_ISSUES = "Known issues";
export const SUMMARY_CHECKS = "Checks on the branch";
export const SUMMARY_NO_CHECKS = "The leader ran no checks.";
export const CHECK_OUTPUT = "output";
export const checkOutputTitle = (command: string): string => `Output of ${command}`;
export const CHECK_TIMED_OUT = "timed out";
export const CLOSE_OUTPUT = "Close";
export const LOADING_OUTPUT = "Loading the whole output...";
export const OUTPUT_EMPTY = "The command printed nothing.";
export const OUTPUT_FAILED = "Could not load the whole output.";
export const OUTPUT_CUT = "The beginning of the output is cut; this is its end.";
export const checkRunning = "running";
export const checkExit = (code: string): string => `exit ${code}`;
export const SUMMARY_CHANGED = { one: "Changed {count} file", other: "Changed {count} files" } as const;
export const SUMMARY_NO_CHANGES = "The branch has no changes.";
export const FILE_STATUS_LETTER = { added: "A", modified: "M", deleted: "D", type_changed: "T", renamed: "R" } as const;
export const FILE_STATUS_WORDS = { added: "added", modified: "modified", deleted: "deleted", type_changed: "type changed", renamed: "renamed" } as const;
/** What assistive technology reads for a renamed file, in place of the letter and the two paths. */
export const renamedFrom = (oldPath: string, newPath: string): string => `Renamed from ${oldPath} to ${newPath}`;
export const VIEW_CHANGES = "View changes";
export const viewChangesLabel = (ref: string, title: string): string => `View changes of ${ref} ${title}`;
export const subtaskChangesTitle = (ref: string, title: string): string => `Changes of ${ref} ${title}`;
export const BRANCH_CHANGES_TITLE = "Files changed on the branch";
export const nothingCommittedApply = (count: number): string =>
  formatPlural(count, {
    one: "Nothing is committed. Apply brings {count} subtask to your folder as uncommitted changes.",
    other: "Nothing is committed. Apply brings {count} subtasks to your folder as uncommitted changes.",
  });
export const SUMMARY_FOOTER_PENDING = "Approving keeps the branch and cleans up the workers. You can still apply afterwards.";
export const SUMMARY_FOOTER = "Nothing is committed. Approving keeps the branch and cleans up the workers.";
export const REQUEST_CHANGES = "Request changes";
export const APPROVE_RESULT = "Approve result";
export const APPROVE_RESULT_FAILED = "Could not approve the result.";
export const CHANGES_TITLE = "Ask for changes";
export const CHANGES_LABEL = "Changes";
export const CHANGES_PLACEHOLDER = "What should change?";
export const CHANGES_HINT = "The leader proposes a change to the plan. Ctrl+Enter sends.";
export const CHANGES_EMPTY = "Write what should change.";
export const changesTooLong = (limit: string): string => `The request is too long: at most ${limit} characters.`;
export const CHANGES_SEND = "Request changes";
export const CHANGES_FAILED = "Could not send the request.";
export const BACK_TO_BOARD = "Back to the board";

// --- Completed (completed.html) --------------------------------------------------------------
export const approvedAgo = (ago: string): string => `You approved the result ${ago}.`;
export const CLEANING_UP = "Removing the worker worktrees and branches...";
export const cleanupDone = (count: string): string =>
  `The ${count} worker worktrees and branches were removed; the orchestration branch keeps all the work.`;
export const cleanupDoneOne = "The worker worktree and branch were removed; the orchestration branch keeps all the work.";
export const CLEANUP_NOTHING = "There was nothing to clean up; the orchestration branch keeps all the work.";
export const CLEANUP_ERRORS = { one: "{count} thing could not be cleaned up", other: "{count} things could not be cleaned up" } as const;
export const CLEANUP_ERRORS_HELP = "Remove them by hand with git worktree remove and git branch -D.";
/** "Nothing was committed on main." follows the clean-up sentence. */
export const nothingCommittedOn = (branch: string): string => `Nothing was committed on ${branch}.`;
export const YOUR_FOLDER = "Your folder";
export const applyAddsFiles = (folder: string): string =>
  `Apply adds their files to ${folder} as uncommitted changes, combined with what you have there. Nothing is staged or committed.`;
export const APPLIES = "Applies";
export const subtaskLabel = (ref: string | null, title: string): string => (ref === null ? title : `${ref} ${title}`);
/** "s1 Export endpoint, 2 files changed" */
export const appliedSubline = (subtasks: string, detail: string): string => `${subtasks}, ${detail}`;
export const undoneAt = (time: string): string => `undone ${time}`;
export const APPLY_RUNNING = "Applying now";
export const UNDO_RUNNING = "Undoing now";
export const APPLY_ROLLED_BACK = "The apply could not be done";
export const HISTORY_MERGED = "History: merged before Apply existed";
export const mergedRecordLine = (branch: string, time: string, commit: string): string => `Merged into ${branch} at ${time} as ${commit}`;
export const mergedRecordLineNoBranch = (time: string, commit: string): string => `Merged at ${time} as ${commit}`;
export const MERGED_RECORD_NOTE = "Shown read-only on orchestrations that were merged by an earlier version.";
export const DO_IT_YOURSELF = "Or merge it yourself";
export const COPY_COMMAND = "Copy the command";
export const WHAT_HAPPENED = "What happened";
export const OPEN_EVERYTHING = "Open the graph and every event";
export const BACK_TO_RESULT = "Back to the result";

// --- Views -----------------------------------------------------------------------------------
export const VIEWS_LABEL = "Views";
export const VIEW_GRAPH = "Graph";
export const VIEW_BOARD = "Board";
export const VIEW_ACTIVITY = "Activity";

// --- Message box -----------------------------------------------------------------------------
export const MESSAGE_LABEL = "Message the leader";
export const MESSAGE_PLACEHOLDER = "Message the leader";
export const MESSAGE_SEND = "Send to the leader";
export const MESSAGE_FAILED = "Could not send the message.";
export const MESSAGES_LABEL = "Messages to the leader";
export const messageTooLong = (limit: string): string => `The message is too long: at most ${limit} characters.`;
export const messageDelivered = (time: string): string => `delivered ${time}`;
export const MESSAGE_WAITING_STOPPED = "waiting, the leader is stopped";
export const MESSAGE_WAITING = "waiting for the leader";

// --- What happened (completed.html) ----------------------------------------------------------
export const HAPPENED = {
  proposed: (version: string): string => `Leader proposed plan v${version}`,
  proposedChange: (version: string): string => `Leader proposed a change, v${version}`,
  approved: (version: string): string => `You approved v${version}`,
  approvedChange: (version: string, change: string): string => `You approved v${version}: ${change}`,
  edited: (version: string): string => `You edited and approved v${version}`,
  editedChange: (version: string, change: string): string => `You edited and approved v${version}: ${change}`,
  rejected: (version: string): string => `You sent feedback on v${version}`,
  answeredWorker: (ref: string): string => `You answered ${ref}`,
  answeredLeader: "You answered the leader",
  messaged: "You messaged the leader",
  checksPassed: (commands: string): string => `Checks passed: ${commands}`,
  checkPassed: (command: string): string => `Check passed: ${command}`,
  checksFailed: (commands: string): string => `Checks failed: ${commands}`,
  checkFailed: (command: string): string => `Check failed: ${command}`,
  summarySent: "Leader sent the summary",
  summarySentRound: (round: string): string => `Leader sent the summary, round ${round}`,
  changesRequested: "You asked for changes",
  resultApproved: "You approved the result",
  applied: (subtasks: string): string => `You applied ${subtasks} to your folder`,
  undidApply: (subtasks: string): string => `You undid the apply of ${subtasks}`,
} as const;
export const COPY = "Copy";
