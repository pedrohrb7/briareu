// Copy of the Activity view: whole sentences, one place (src/CLAUDE.md). Numbers arrive formatted.

import { formatList, formatPlural } from "../../lib/format";

export const ACTIVITY_LABEL = "Activity, newest first";
export const FILTERS_LABEL = "Filter the timeline";
export const FILTER_ALL = "All";
export const FILTER_LEADER = "Leader";
export const FILTER_PLANS = "Plans";
export const FILTER_QUESTIONS = "Questions";
export const FILTER_MESSAGES = "Messages";
export const FILTER_CHECKS = "Checks";
export const FILTER_WORKERS = "Workers";
export const TOOL_CALLS = "Tool calls";
export const SHOW_OLDER = "Show older activity";
export const EMPTY = "Nothing has happened yet.";
export const LOADING = "Loading the leader's log...";
export const LOAD_ERROR = "Could not load the leader's log.";
export const RETRY = "Retry";

export const WHO_YOU = "You";
export const WHO_LEADER = "Leader";
export const WHO_CHECK = "Check";
export const WHO_THE_LEADER = "The leader";

export const STARTED = "started the orchestration";
export const LEADER_TOOK_TURN = "worked";
export const LEADER_ERROR = "hit an error";
export const LEADER_OFF_PLAN = "refused a plan";
export const proposedPlan = (version: string, replan: boolean): string =>
  replan ? `proposed a change, plan v${version}` : `proposed plan v${version}`;
export const planSubtasks = (count: number, titles: string): string =>
  formatPlural(count, { one: "{count} subtask: ", other: "{count} subtasks: " }) + titles;
export const editedPlan = (from: string, version: string): string => `edited plan v${from} into plan v${version}`;
export const approvedPlan = (version: string): string => `approved plan v${version}`;
export const rejectedPlan = (version: string): string => `sent feedback on plan v${version}`;
export const MESSAGED = "messaged the leader";
export const startedWorker = (afterRefs: readonly string[], from: string | null, attempt: number, attemptText: string): string => {
  const parts = [attempt > 1 ? `started attempt ${attemptText}` : "started"];
  if (afterRefs.length > 0) {
    parts.push(`after ${formatList(afterRefs)}`);
  }
  return from === null ? parts.join(" ") : `${parts.join(" ")}, from ${from}`;
};
/** The leader started several workers in one go: "started s1 Export endpoint and s2 CSV formatter". */
export const startedTogether = (workers: readonly string[]): string => `started ${formatList(workers)}`;
/** The line under it: where they start from, and which subtasks wait for them. */
export const startedAtOnce = (count: number, from: string | null): string => {
  const everyone = count === 2 ? "Both" : "All";
  return from === null ? `${everyone} at once.` : `${everyone} from ${from}, at once.`;
};
export const waitFor = (waiting: readonly string[], blockers: readonly string[]): string =>
  formatPlural(waiting.length, {
    one: `${formatList(waiting)} waits for ${formatList(blockers)}.`,
    other: `${formatList(waiting)} wait for ${formatList(blockers)}.`,
  });
export const forwardedFrom = (ref: string): string => `forwarded the question from ${ref}`;
export const FORWARDED_WORKER = "forwarded a question from a worker";
export const WORKER_FAILED = "failed";
export const WORKER_CANCELLED = "was cancelled";
export const acceptedSubtask = (ref: string, title: string): string => `accepted ${ref} ${title}`;
export const askedYou = (who: string): string => `${who} asked you`;
export const ASKED_LEADER = "asked the leader";
export const ASKED_YOU = "asked you";
export const LEADER_ASKED_YOU = "The leader asked you";
export const answeredQuestion = (ref: string): string => `answered ${ref}`;
export const suggests = (text: string): string => `Suggests: ${text}`;
export const waiting = (span: string): string => `waiting ${span}`;
export const checkPassed = "passed";
export const checkFailed = (code: string | null, signal: string | null, timedOut: boolean): string =>
  timedOut ? "timed out" : code !== null ? `failed with exit code ${code}` : signal !== null ? `stopped by signal ${signal}` : "failed";
export const checkRunning = "is running";
export const CHECK_STOPPED = "was stopped";
export const checkRefused = (reasons: string): string => `was refused: ${reasons}`;
export const SUMMARY_WRITTEN = "finished and wrote the summary";
export const APPROVED_RESULT = "approved the result";
export const CHANGES_REQUESTED = "asked for changes";
export const dispatchHalted = (message: string): string => `stopped starting workers: ${message}`;
export const toolRefused = (tool: string, message: string): string => `was refused ${tool}: ${message}`;
export const mergedInto = (branch: string): string => `merged into ${branch}`;
export const CLEANED_UP = "cleaned up the worktrees";
export const tokens = (count: string): string => `${count} tokens`;
export const readAt = (time: string): string => `read ${time}`;
export const deliveredAt = (time: string): string => `delivered ${time}`;
export const WAITING_STOPPED = "waiting, the leader is stopped";
export const WAITING_LEADER = "waiting for the leader";

// Apply to my folder, notices and git commands (spec Design 10 and 8.2)
export const UNDO = "Undo";
export const nothingCommitted = "Nothing was committed.";
/** "s1 Export endpoint, up to 4c1e0b2. Nothing was committed." */
export const appliedBody = (subtasks: readonly string[], upTo: string | null): string => {
  const names = formatList(subtasks);
  const where = upTo === null ? "" : `, up to ${upTo}`;
  return `${names}${where}. ${nothingCommitted}`;
};
export const markersConfirmedAt = (time: string): string => `You confirmed the conflict markers at ${time}.`;
export const undoneAt = (time: string): string => `undone ${time}`;
export const applyRolledBack = (subtasks: number): string =>
  formatPlural(subtasks, { one: "The apply of {count} subtask was rolled back", other: "The apply of {count} subtasks was rolled back" });
export const applyingNow = (subtasks: number): string =>
  formatPlural(subtasks, { one: "Applying {count} subtask to your folder", other: "Applying {count} subtasks to your folder" });
export const ROLLED_BACK_BODY = "Your folder was put back as it was.";
/** "1 file left as it is" and why, one clause per file. */
export const leftBody = (count: number, files: readonly { path: string; reason: string }[]): string =>
  `${formatPlural(count, { one: "{count} file left as it is: ", other: "{count} files left as they are: " })}${files
    .map((file) => `${file.path}, ${file.reason}`)
    .join("; ")}.`;
export const GIT_REMOTE_RAN = "ran a git command that reached beyond its folder";
export const ALSO_IN_NEEDS_YOU = "Also in Needs you.";
export const GIT_REFUSED = "was refused a git command";

// The first commit Briareu made at the user's request (plan rule 76)
export const FIRST_COMMIT_WHO = "First commit";
const FIRST_COMMIT_MADE = " made at your request on ";
const firstCommitTail = (time: string, files: number): string =>
  ` at ${time}: ${formatPlural(files, { one: "{count} file", other: "{count} files" })}`;
/** "First commit 1a2b3c4 made at your request on main at 14:03: 128 files", in the pieces the Activity draws. */
export const firstCommitSegments = (hash: string, branch: string, time: string, files: number): readonly { text: string; mono?: true }[] => [
  { text: hash, mono: true },
  { text: FIRST_COMMIT_MADE },
  { text: branch, mono: true },
  { text: firstCommitTail(time, files) },
];
/** The whole line as plain text: the tooltip and the screen-reader words of a manual header's label. */
export const firstCommitLine = (hash: string, branch: string, time: string, files: number): string =>
  `${FIRST_COMMIT_WHO} ${hash}${FIRST_COMMIT_MADE}${branch}${firstCommitTail(time, files)}`;
