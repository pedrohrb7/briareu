// Copy of Apply to my folder: the dialog, the header line, the toasts and the undo result (spec
// Design 10 and 16.9, plan rules 3 to 17 and 52 to 56). Whole sentences, one place
// (src/CLAUDE.md); numbers arrive as numbers and are formatted here.

import type { AppliedSubtask } from "../../bindings/AppliedSubtask";
import type { ApplyBlocker } from "../../bindings/ApplyBlocker";
import type { ApplyConflict } from "../../bindings/ApplyConflict";
import type { ApplyView } from "../../bindings/ApplyView";
import type { ConflictKind } from "../../bindings/ConflictKind";
import type { UndoLeftReason } from "../../bindings/UndoLeftReason";
import { visibleText } from "../diff/diffModel";
import { formatClockShort, formatList, formatNumber, formatPlural } from "../../lib/format";

// --- The dialog -----------------------------------------------------------------------------

export const APPLY_TITLE = "Apply to my folder";
export const APPLY_RESULT_TITLE = "Apply this result";
export const APPLY = "Apply";
export const CANCEL = "Cancel";
export const CLOSE = "Close";
export const BACK = "Back";
export const REFRESH = "Refresh";
export const TRY_AGAIN = "Try again";
export const APPLYING_TITLE = "Applying to my folder";
export const APPLYING_BUTTON = "Applying";
export const LOADING = "Checking what the apply will do";
export const FILES_LABEL = "Files in this apply";
export const CONFLICT_FILES_LABEL = "Conflicting files";
export const GROUP_CONFLICTS = "Conflicting files";
export const GROUP_GET_MARKERS = "Get conflict markers";
export const GROUP_KEEP_YOURS = "Keep your version";
export const GROUP_UNCHANGED = "Already in your folder";
export const GROUP_ADDED = "Added";
export const GROUP_CHANGED = "Changed";
export const GROUP_DELETED = "Deleted";
export const GROUP_RENAMED = "Renamed";
export const NONE = "None";
export const FOOT_NOTE = "Nothing is staged, committed or pushed. Your own uncommitted edits are kept, and Undo last apply puts every file back.";
export const COMBINED_WITH_YOURS = "Combined with your edits";
export const COMBINED_NOTE = "Only the agents' lines show as changes; your own edits are context.";
export const ALREADY_IN_FOLDER = "Already in your folder";
export const ALREADY_IN_FOLDER_NOTE = "Your folder has this file as the agents left it, so the apply does not touch it.";

/** "As of 14:05": the folder as the preview saw it (rule 41). */
export const asOf = (time: number): string => `As of ${formatClockShort(time)}`;

/** "/repo on main", or on a detached HEAD. */
export const onBranch = (branch: string | null): string => (branch === null ? "on a detached HEAD" : `on ${branch}`);

const subtaskText = (subtask: AppliedSubtask): string => (subtask.ref === null ? subtask.title : `${subtask.ref} ${subtask.title}`);

/** The line under the folder: what the apply brings (rule 6). */
export function bringsText(manual: boolean, subtasks: readonly AppliedSubtask[], files: number): string {
  if (manual) {
    const title = subtasks[0]?.title ?? "";
    return `Brings the result of ${title}: ${formatPlural(files, { one: "{count} changed file", other: "{count} changed files" })}, as uncommitted changes, combined with what you have there.`;
  }
  const names = formatList(subtasks.map(subtaskText));
  return `${formatPlural(subtasks.length, { one: "Brings {count} subtask: ", other: "Brings {count} subtasks: " })}${names}.`;
}

/** The orchestration started somewhere else than the folder is now (the edge case of rule 5). */
export const startedFrom = (branch: string | null): string =>
  `The orchestration started from ${branch ?? "a detached HEAD"}. Applying works on whatever branch is checked out.`;

/** The summary line after a `changed` outcome: what the new preview holds. */
export const changedCounts = (subtasks: number, files: number): string =>
  `Now: ${formatPlural(subtasks, { one: "{count} subtask", other: "{count} subtasks" })}, ${formatPlural(files, { one: "{count} file", other: "{count} files" })}.`;

/** The banner of a `changed` outcome: the folder moved since the preview (rule 27). */
export const changedSince = (branch: string | null | undefined): string =>
  branch === undefined
    ? "Your folder changed since this preview. Nothing was written. Check what the apply will do now."
    : `Your folder changed since this preview: it is now ${onBranch(branch)}. Nothing was written. Check what the apply will do now.`;

export const CONFIRMATION_VOID =
  "Your folder changed while you were reviewing the conflict markers. Nothing was written, and your confirmation does not carry over to this new preview. Review the conflict markers again.";
export const recomputedAt = (time: number): string => `The preview was recomputed at ${formatClockShort(time)}.`;

// --- Conflicts (rules 9 and 26) --------------------------------------------------------------

export const conflictsTitle = (count: number): string =>
  formatPlural(count, { one: "{count} file conflicts with your changes", other: "{count} files conflict with your changes" });
export const CONFLICTS_INTRO =
  "Nothing was written. You and the agents changed these files in the same place. Select a file to see both sides.";
export const CONFLICTS_INTRO_SHORT = "Nothing was written. Select a file to see both sides.";
export const moreApply = (count: number): string =>
  formatPlural(count, { one: "{count} more file applies without conflict.", other: "{count} more files apply without conflict." });
export const TABS_LABEL = "Views of this file";
export const TAB_YOURS = "Your change";
export const TAB_AGENTS = "The agents' change";
export const TAB_MARKERS = "With conflict markers";
export const CAPTION_YOURS = "Your change: the start of the orchestration against your folder now.";
export const CAPTION_AGENTS = "The agents' change: the start of the orchestration against the agents' version.";
export const CAPTION_MARKERS =
  "With conflict markers: your folder now against the file as it would be written if you apply with conflict markers. Marked lines are the ones Briareu adds.";
export const CAPTION_KEEPS_YOURS = "With conflict markers: this file keeps your version.";
export const KEEPS_YOURS_TITLE = "Your version stays; the agents' version is named in the result";
export const agentsVersionAt = (where: string): string => `The agents' version can be read at ${visibleText(where)}.`;
export const AGENTS_VERSION_DELETED = "The agents deleted this file, so there is no agents' version to read.";
export const RULE_MARKERS =
  "Applying with conflict markers would write both versions of this file between marker lines. Cancel leaves it as it is.";
export const RULE_KEEPS_YOURS = "This file keeps your version. Cancel leaves everything as it is.";
export const WARNING_MARKERS =
  "With conflict markers, text files get both versions between <<<<<<< and >>>>>>> lines, which can break your running project until you resolve them. A deleted, binary or renamed file keeps your version, and the result names the agents'. Nothing is written until you confirm in the next step.";
export const REVIEW_MARKERS = "Review conflict markers";
export const RESOLUTION_MARKERS = "Markers";
export const RESOLUTION_KEEPS_YOURS = "Keeps yours";

const THE_AGENTS = "the agents";

/** What both sides did to a conflicting path, in a sentence (rule 9). */
export function conflictSentence(conflict: ApplyConflict): string {
  const kind: ConflictKind = conflict.kind;
  const target = (side: ApplyConflict["yours"]): string => side.to === null ? "another name" : visibleText(side.to);
  switch (kind) {
    case "same_lines":
      return `You and ${THE_AGENTS} changed the same lines.`;
    case "both_added":
      return `You and ${THE_AGENTS} each created this file, with different content.`;
    case "deleted_by_you":
      return `You deleted it, and ${THE_AGENTS} changed it.`;
    case "deleted_by_agent":
      return `${capital(THE_AGENTS)} deleted it, and you changed it.`;
    case "renamed_by_you":
      return `You renamed it to ${target(conflict.yours)}, and ${THE_AGENTS} changed it.`;
    case "renamed_by_agent":
      return `${capital(THE_AGENTS)} renamed it to ${target(conflict.agent)}, and you changed it.`;
    case "binary":
      return `You and ${THE_AGENTS} both changed this binary file.`;
    case "mode":
      return `You and ${THE_AGENTS} changed the permissions in different ways.`;
    case "submodule":
      return `You and ${THE_AGENTS} both changed this submodule.`;
    case "file_directory":
      return "One side has a file where the other has a folder.";
    case "ignored_file":
      return "Your folder ignores this path, so Briareu does not write it.";
    case "symlink_in_path":
      return "A symbolic link in your folder is in the way of this path.";
    case "case_clash":
      return "Your folder has another file whose name differs only in upper and lower case.";
    case "outside_sparse":
      return "This path is outside your sparse checkout.";
  }
}

const capital = (text: string): string => text.charAt(0).toUpperCase() + text.slice(1);

// --- The confirmation step (rules 52 to 56) --------------------------------------------------

export const CONFIRM_TITLE = "Apply with conflict markers?";
export const CONFIRM_INTRO = "Nothing is written yet. This is the file as it would be written to your folder.";
export const CONFIRM_INTRO_NONE = "Nothing is written yet. Only files that keep your version conflict.";
export const CONFIRM_WARNING = "Conflict markers can break your running project until you resolve them. Undo last apply puts every file back.";
export const CONFIRM_WARNING_NONE =
  "No file gets conflict markers: your version of these files stays. Your files stay exactly as they are; the agents' versions are named in the result.";
export const confirmCaption = (path: string): string =>
  `With conflict markers: ${visibleText(path)}, the first file that gets markers. Select another file in the list to read it.`;
export const MARKERS_TOO_LARGE_NOTE = "You can still confirm: read the file in your folder after the apply.";
export const writeMarkers = (count: number): string =>
  formatPlural(count, { one: "Write conflict markers to {count} file", other: "Write conflict markers to {count} files" });
export const keepYours = (count: number): string =>
  `Apply and keep your version of ${formatPlural(count, { one: "{count} file", other: "{count} files" })}`;
export const agentsVersionCaption = (version: string | null): string =>
  version === null ? "The agents deleted it" : `Agents' version: ${visibleText(version)}`;

// --- Applying, failing -----------------------------------------------------------------------

export const applyingFiles = (count: number): string =>
  formatPlural(count, { one: "Writing {count} file", other: "Writing {count} files" });
export const APPLYING_NOTE = "It finishes, or your folder stays exactly as it was, even if the app closes. It cannot be stopped halfway.";
export const FAILED_TITLE = "The apply could not be done";
export const EXPIRED = "This preview is out of date. Refresh to check what the apply will do now.";
export const ROLLED_BACK = "Your folder was put back as it was.";
export const rolledBackWithLeft = (files: readonly string[]): string =>
  `These files could not be put back, check them: ${formatList(files.map(visibleText))}.`;

/** Why an apply or undo cannot start; nothing changed. */
export function blockerText(blocker: ApplyBlocker): string {
  switch (blocker.kind) {
    case "repo_missing":
      return "The repository is no longer there. The work is still recorded; restore the repository and try again.";
    case "not_a_repository":
      return "The folder is no longer a git repository. The work is still recorded; restore the repository and try again.";
    case "bare_repository":
      return "The repository is bare and has no working tree to apply to.";
    case "operation_in_progress":
      return `A ${blocker.operation} is in progress in your folder. Finish or abort it there, then try again.`;
    case "nothing_to_apply":
      return "There is nothing new to apply.";
    case "apply_in_progress":
      return "Another apply or undo is running. Wait for it to end, then try again.";
    case "not_applicable":
      return `This result cannot be applied: ${visibleText(blocker.reason)}`;
    case "result_unavailable":
      return "The accepted work is no longer available.";
    case "unsafe_path":
      return `The work has a path that cannot be applied safely: ${visibleText(blocker.path)}`;
    case "not_last_apply":
      return "Only the latest apply can be undone.";
    case "already_undone":
      return "This apply was already undone.";
  }
}

// --- After applying and undoing --------------------------------------------------------------

const lastSegment = (path: string): string => path.replace(/[\\/]+$/, "").split(/[\\/]/).at(-1) ?? path;

/** The folder's name, as the sentences say it: "sales". */
export const folderName = (folder: string): string => visibleText(lastSegment(folder) || folder);

const subtasksText = (count: number): string => formatPlural(count, { one: "{count} subtask", other: "{count} subtasks" });
const filesText = (count: number): string => formatPlural(count, { one: "{count} file", other: "{count} files" });

/** How many paths an apply wrote and how many of them hold markers (the `applied` record's counts). */
export function appliedCounts(apply: ApplyView): { changed: number; withMarkers: number; keptYours: number } {
  let changed = 0;
  let withMarkers = 0;
  let keptYours = 0;
  for (const file of apply.files) {
    if (file.outcome === "conflict_markers") {
      withMarkers += 1;
      changed += 1;
    } else if (file.outcome === "written" || file.outcome === "combined") {
      changed += 1;
    } else if (file.outcome === "kept_yours") {
      keptYours += 1;
    }
  }
  return { changed, withMarkers, keptYours };
}

/** "Applied 4 subtasks to sales (main)". */
export const appliedHeadline = (apply: ApplyView): string =>
  `Applied ${subtasksText(apply.subtasks.length)} to ${folderName(apply.folder)} (${apply.folder_branch ?? "detached HEAD"})`;

/** "6 files changed, 2 with conflict markers". */
export function appliedDetail(apply: ApplyView): string {
  const { changed, withMarkers } = appliedCounts(apply);
  const parts = [`${filesText(changed)} changed`];
  if (withMarkers > 0) {
    parts.push(`${formatNumber(withMarkers)} with conflict markers`);
  }
  return parts.join(", ");
}

/** The toast after an apply: one sentence (plan, "After applying"). */
export const appliedToast = (apply: ApplyView): string => `${appliedHeadline(apply)}: ${appliedDetail(apply)}.`;
export const UNDO = "Undo";
export const UNDO_LAST = "Undo last apply";
export const SHOW_FILES = "Show files";

/** "Undid the apply of 4 subtasks". */
export const undidHeadline = (apply: ApplyView): string => `Undid the apply of ${subtasksText(apply.subtasks.length)}`;

/** "2 files restored". */
export const undidRestored = (apply: ApplyView): string => `${filesText(apply.undo?.restored.length ?? 0)} restored`;

/** "2 files restored", or "2 files restored, 3 left as they are". */
export function undidDetail(apply: ApplyView): string {
  const restored = apply.undo?.restored.length ?? 0;
  const left = apply.undo?.left.length ?? 0;
  const parts = [`${filesText(restored)} restored`];
  if (left > 0) {
    parts.push(`${formatNumber(left)} left as they are`);
  }
  return parts.join(", ");
}
export const undidToast = (apply: ApplyView): string => `${undidHeadline(apply)}: ${undidDetail(apply)}.`;

export const UNDO_FAILED = "The apply could not be undone.";

// The result dialog of an undo (rule 13).
export const UNDO_RESTORED_LABEL = "restored to how they were before";
export const UNDO_LEFT_LABEL = "Left as they are";
export const UNDO_LEFT_NOTE = "Fix these by hand. Nothing you did after the apply was touched.";
/** The same reasons inside a sentence about the file ("..., you changed it after the apply"). */
export const LEFT_REASON_INLINE: Record<UndoLeftReason, string> = {
  changed_after: "you changed it after the apply",
  committed: "you committed it: it matches your last commit, not the apply",
  staged: "you staged it after the apply",
};
export const restoredLine = (count: number): string =>
  formatPlural(count, { one: "{count} file restored to how it was before", other: "{count} files restored to how they were before" });
export const LEFT_REASON: Record<UndoLeftReason, string> = {
  changed_after: "You changed it after the apply.",
  committed: "You committed it: it matches your last commit, not the apply.",
  staged: "You staged it after the apply.",
};

// --- The header line (rule 23) ---------------------------------------------------------------

export const FOLDER_GROUP = "Your folder";
export const APPLY_TO_FOLDER = "Apply to my folder";
export const OPEN_FOLDER = "Open folder";
export const OPEN_FOLDER_LABEL = "Open folder, the orchestration worktree";
export const COPY_PATH = "Copy path";
export const COPY_PATH_LABEL = "Copy path of the orchestration worktree";
export const GIT_REMOTES_ALLOWED = "Git remotes allowed";
export const NOTHING_ACCEPTED = "Nothing accepted yet";
export const APPLYING_NOW = "Applying to your folder";
export const pendingSubtasks = (count: number): string =>
  formatPlural(count, { one: "{count} accepted subtask not applied", other: "{count} accepted subtasks not applied" });
export const pendingResults = (count: number): string =>
  formatPlural(count, { one: "{count} finished result not applied", other: "{count} finished results not applied" });
export const appliedAt = (subtasks: number, time: number): string =>
  `${subtasksText(subtasks)} applied to your folder at ${formatClockShort(time)}. Nothing new to apply.`;
export const REPO_MISSING_APPLY = "The repository is missing, so nothing can be applied.";

// --- Notices ---------------------------------------------------------------------------------

export const DISMISS = "Dismiss";
export const DISMISS_FAILED = "The notice could not be dismissed.";
export const SHOW = "Show";
export const NOTICE_UNKNOWN = "Something needs your attention";
export const NOTICE_UNKNOWN_TEXT = "Loading the details.";

/** "Conflict markers in 2 files from the apply at 14:06". */
export const markersTitle = (count: number, time: number | null): string =>
  `${formatPlural(count, { one: "Conflict markers in {count} file", other: "Conflict markers in {count} files" })}${time === null ? "" : ` from the apply at ${formatClockShort(time)}`}`;
export const MARKERS_TEXT = "Resolve the markers in your editor; they can break your running project until you do.";

/** A phrase ("the leader", "a worker") starts the sentence with a capital; a subtask ref ("s2") stays as it is. */
const startOfSentence = (who: string): string => (/\s/.test(who) ? capital(who) : who);
export const remoteTitle = (who: string): string => `${startOfSentence(visibleText(who))} ran a git command that reaches beyond its folder`;
export const REMOTE_TEXT = "Allowed because git remotes are on for this orchestration.";

export const repositoryChangedTitle = (who: string): string => `Your repository changed while ${visibleText(who)} was running`;
export const REPOSITORY_CHANGED_TEXT = "Briareu did not make these changes. If you did not either, check your repository.";
export const repositoryUncheckedTitle = (who: string, reason: string | null): string =>
  `Briareu could not check your repository after ${visibleText(who)}${reason === null || reason === "" ? "" : `: ${visibleText(reason)}`}`;

const REF_PREFIX = /^refs\/(heads|tags|remotes)\//;
/** A ref as the user knows it: without `refs/heads/`. */
export const refName = (name: string): string => visibleText(name.replace(/^refs\/heads\//, ""));
const refKind = (name: string): "branch" | "tag" | "remote branch" | "ref" => {
  const match = REF_PREFIX.exec(name);
  if (match === null) {
    return "ref";
  }
  return match[1] === "heads" ? "branch" : match[1] === "tags" ? "tag" : "remote branch";
};
const shortId = (id: string): string => id.slice(0, 7);

/** The lines of one repository change: "main moved 4f2a91c -> 9e01b7a". */
export function refChangeLine(change: { name: string; change: "created" | "moved" | "deleted" | "broken"; from: string | null; to: string | null }): string {
  const name = visibleText(REF_PREFIX.test(change.name) ? change.name.replace(REF_PREFIX, "") : change.name);
  const kind = refKind(change.name);
  switch (change.change) {
    case "created":
      return `New ${kind} ${name}`;
    case "moved":
      return `${name} moved ${change.from === null ? "" : shortId(change.from)} -> ${change.to === null ? "" : shortId(change.to)}`.replace(/ {2}/g, " ");
    case "deleted":
      return `${capital(kind)} ${name} deleted`;
    case "broken":
      return `Broken ref ${name}`;
  }
}

/** "HEAD now points at other (was main)". */
export const headChangeLine = (head: { from: string; to: string }): string => {
  const side = (value: string): string => (value.startsWith("refs/") ? refName(value) : visibleText(shortId(value)));
  return `HEAD now points at ${side(head.to)} (was ${side(head.from)})`;
};

/** "Repository changed while s2 was running: 3 refs" (the activity line). */
export const repositoryChangedActivity = (who: string, refs: number, head: boolean): string => {
  const count = refs + (head ? 1 : 0);
  return `Repository changed while ${visibleText(who)} was running: ${formatPlural(count, { one: "{count} ref", other: "{count} refs" })}`;
};
export const repositoryUncheckedActivity = (who: string, reason: string | null): string =>
  `Repository not checked after ${visibleText(who)}${reason === null || reason === "" ? "" : `: ${visibleText(reason)}`}`;

export const THE_LEADER = "the leader";
export const A_WORKER = "a worker";
