// Copy of the plan review and the replan review: whole sentences, one place (src/CLAUDE.md).

import type { PlanDiff } from "../../bindings/PlanDiff";
import type { PlanField } from "../../bindings/PlanField";
import { formatList, formatPlural, joinFacts } from "../../lib/format";

// --- Headings ---------------------------------------------------------------------------------
export const PLAN_HEADING = "The leader's plan";
export const REPLAN_HEADING = "The leader proposes a change";
export const REPLAN_STAGE = "Replan to approve";
export const planMeta = (version: string, when: string): string => joinFacts([`version ${version}`, when]);
export const replanMeta = (version: string, counts: readonly string[]): string => joinFacts([`version ${version}`, ...counts]);
export const feedbackBy = (when: string): string => `You, ${when}:`;
export const LEAVE_REVIEW = "Back to the board";
export const LEADER_PAUSED = "The leader is paused and wakes up when you approve or send feedback.";

/** The counts of "version 3 · 1 changed · 1 added", only those that are not zero. */
export function diffCounts(diff: PlanDiff): string[] {
  const counts: string[] = [];
  if (diff.changed.length > 0) counts.push(formatPlural(diff.changed.length, { one: "{count} changed", other: "{count} changed" }));
  if (diff.added.length > 0) counts.push(formatPlural(diff.added.length, { one: "{count} added", other: "{count} added" }));
  if (diff.removed.length > 0) counts.push(formatPlural(diff.removed.length, { one: "{count} removed", other: "{count} removed" }));
  if (diff.rerun.length > 0) counts.push(formatPlural(diff.rerun.length, { one: "{count} to run again", other: "{count} to run again" }));
  return counts;
}

/** The inbox line of a replan, "s3 changed, 1 added". */
export function replanNeedsText(diff: PlanDiff): string {
  const parts: string[] = [];
  if (diff.changed.length > 0) parts.push(`${formatList(diff.changed.map((change) => change.ref))} changed`);
  if (diff.added.length > 0) parts.push(formatPlural(diff.added.length, { one: "{count} added", other: "{count} added" }));
  if (diff.removed.length > 0) parts.push(formatPlural(diff.removed.length, { one: "{count} removed", other: "{count} removed" }));
  if (diff.rerun.length > 0) parts.push(`${formatList(diff.rerun.map((again) => again.ref))} to run again`);
  return parts.join(", ");
}

// --- The table --------------------------------------------------------------------------------
export const PLAN_TABLE = "Subtasks of the plan";
export const REPLAN_TABLE = "Subtasks of the plan with the changes";
export const COLUMN_SUBTASK = "Subtask";
export const COLUMN_MODEL = "Model";
export const COLUMN_RUNS = "Runs";
export const COLUMN_CHANGE = "Change";
export const COLUMN_ACTIONS = "Actions";
export const MODEL_DEFAULT = "default";
export const REF_NEW = "new";
export const RUNS_AT_ONCE = "at once";
export const runsAfterOne = (label: string, title: string): string => `after ${label} ${title}`;
export const runsAfter = (labels: string): string => `after ${labels}`;

// --- Changes ----------------------------------------------------------------------------------
export const CHANGE_ACCEPTED = "accepted";
export const CHANGE_UNCHANGED = "unchanged";
export const CHANGE_ADDED = "added";
export const CHANGE_REMOVED = "removed";
export const CHANGE_RERUN = "rerun";

const FIELD_NAMES: Record<PlanField, string> = {
  title: "title",
  brief: "brief",
  provider: "model",
  model: "model",
  depends_on: "dependencies",
  position: "order",
};

const FIELD_ORDER: readonly PlanField[] = ["title", "brief", "model", "provider", "depends_on", "position"];

/** "brief changed", "title and brief changed": the fields in one phrase, always in the same order. */
export function changedText(fields: readonly PlanField[]): string {
  const ordered = FIELD_ORDER.filter((field) => fields.includes(field));
  const names = [...new Set(ordered.map((field) => FIELD_NAMES[field]))];
  return `${formatList(names)} changed`;
}

export const runningRestart = (attempt: string): string => `running now, approving restarts it as attempt ${attempt}`;
export const RUNNING_STOP = "running now, approving stops it";

// --- Editing ----------------------------------------------------------------------------------
export const editLabel = (position: string): string => `Edit subtask ${position}`;
export const moreLabel = (position: string): string => `More actions for subtask ${position}`;
export const titleLabel = (position: string): string => `Title of subtask ${position}`;
export const briefLabel = (position: string): string => `Brief of subtask ${position}`;
export const modelLabel = (position: string): string => `Model of subtask ${position}`;
export const MODEL_PLACEHOLDER = "Default model";
export const TITLE_PLACEHOLDER = "What this subtask does";
export const BRIEF_PLACEHOLDER = "What the worker should do, with the files and constraints it needs. This is its whole prompt.";
export const DONE = "Done";
export const MOVE_UP = "Move up";
export const MOVE_DOWN = "Move down";
export const REMOVE = "Remove";
export const ADD_SUBTASK = "+ Add subtask";
export const ADD_DEPENDENCY = "Add a dependency";
export const dependencyMenuLabel = (position: string): string => `Dependencies of subtask ${position}`;
export const DEPENDENCY_CYCLE = "would create a cycle";
export const removeDependencyLabel = (name: string): string => `Remove the dependency on ${name}`;
export const dependencyChip = (name: string): string => `after ${name}`;
export const subtaskName = (position: string): string => `Subtask ${position}`;
export const movedAnnouncement = (name: string, position: string, total: string): string => `${name} moved to position ${position} of ${total}`;
export const removedAnnouncement = (name: string): string => `${name} removed`;

// --- Loading the whole briefs -----------------------------------------------------------------
export const LOADING_BRIEFS = "Loading the whole briefs...";
export const BRIEFS_FAILED = "Could not load the whole briefs. Editing waits for them.";
export const BRIEFS_RETRY = "Try again";

// --- Footer -----------------------------------------------------------------------------------
export const REPLAN_KEEPS_RUNNING = "Work this change does not touch keeps running while you decide.";
export const editsText = (count: number, version: string): string =>
  formatPlural(count, {
    one: `{count} edit, saved as version ${version} when you approve`,
    other: `{count} edits, saved as version ${version} when you approve`,
  });
export const NEEDS_A_SUBTASK = "Add a subtask to approve.";
export const problemsText = (count: number): string =>
  formatPlural(count, { one: "Fix {count} problem to approve.", other: "Fix {count} problems to approve." });
export const SEND_FEEDBACK = "Send feedback";
export const APPROVE_PLAN = "Approve plan";
export const APPROVE_CHANGE = "Approve change";
export const APPROVE_PLAN_FAILED = "Could not approve the plan.";
export const APPROVE_CHANGE_FAILED = "Could not approve the change.";
export const REVIEW_REFUSED = "The core refused the plan:";

// --- Newer version ----------------------------------------------------------------------------
export const newerWithEdits = (from: string, to: string): string =>
  `The leader sent version ${to} while you were editing version ${from}. Your edits to version ${from} were dropped.`;
export const NOTICE_DISMISS = "Dismiss";

// --- Feedback dialog --------------------------------------------------------------------------
export const FEEDBACK_TITLE = "Send feedback to the leader";
export const FEEDBACK_LABEL = "Feedback";
export const FEEDBACK_PLACEHOLDER = "What should the leader change?";
export const FEEDBACK_HINT = "The leader proposes a new plan. Ctrl+Enter sends.";
export const FEEDBACK_EMPTY = "Write what the leader should change.";
export const feedbackTooLong = (limit: string): string => `The feedback is too long: at most ${limit} characters.`;
export const FEEDBACK_KEEP = "Cancel";
export const FEEDBACK_FAILED = "Could not send the feedback.";
