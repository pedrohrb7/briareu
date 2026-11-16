// Copy of the code viewer, the file list and the changes dialog (spec Design 16.1, 16.3, 16.9).
// Whole sentences, one place, so it can be translated later (src/CLAUDE.md). Numbers come from
// lib/format.ts.

import type { CodeChange } from "../../bindings/CodeChange";
import type { DiffUnavailableReason } from "../../bindings/DiffUnavailableReason";
import type { LineEnding } from "../../bindings/LineEnding";
import { formatFileSize, formatNumber, formatPlural, shortSha } from "../../lib/format";

// States of a diff view (rule 48)
export const DIFF_LOADING = "Loading the changes";
export const DIFF_NONE_SELECTED = "Select a file to see its changes";
export const DIFF_ERROR = "The changes could not be loaded.";
export const DIFF_PREVIEW_EXPIRED = "This preview is out of date, so its changes cannot be shown. Refresh to see them again.";
export const RETRY = "Try again";
export const REFRESH = "Refresh";
export const BACK_TO_FILES = "Back to files";
export const NO_FILES = "No files to show.";

// Controls of the viewer
export const SHOW_WHOLE_FILE = "Show whole file";
export const SHOW_CHANGES_ONLY = "Show changes only";
export const PREVIOUS_CHANGE = "Previous change";
export const NEXT_CHANGE = "Next change";
export const OPEN_FOLDER = "Open folder";
export const OPEN_USER_FOLDER = "Open your folder";
export const OPEN_WORKER_FOLDER = "Open the worker's folder";
export const OPEN_ORCHESTRATION_FOLDER = "Open the orchestration's folder";
export const NO_CHANGES_POSITION = "No changes";
export const CONFLICT_MARKER_TAG = "conflict marker";
export const LINE_ENDING_TAG = "line ending changes";
export const LINE_CUT_TAG = "line shortened";
export const CODE_CHANGES_LABEL = (path: string): string => `Changes in ${path}`;
export const FILE_LIST_NOTE_RENAMED = (oldPath: string, newPath: string): string =>
  `Renamed from ${oldPath} to ${newPath}`;

/** The sub-line of a renamed file: the sentence, with `{old}` and `{new}` set in monospace by the viewer. */
export const RENAMED_SENTENCE = "Renamed from {old} to {new}";

/** "1 change", "5 changes": the position before one is selected. */
export const changesCount = (count: number): string => formatPlural(count, { one: "{count} change", other: "{count} changes" });

/** The two buttons and the position share this word: "Change 2 of 5". */
export const changePosition = (index: number, total: number): string =>
  `Change ${formatNumber(index + 1)} of ${formatNumber(total)}`;

/** The header's word for what happens to the file (rule 31). */
export const WHAT: Record<CodeChange, string> = {
  added: "Added",
  modified: "Changed",
  deleted: "Deleted",
  renamed: "Renamed",
  unchanged: "No changes",
};

/** The header read as a sentence by assistive technology (rule 50). */
export function headerSpoken(
  path: string,
  what: string,
  added: number | null,
  removed: number | null,
): string {
  const parts = [path, what.toLowerCase()];
  if (added !== null) {
    parts.push(formatPlural(added, { one: "{count} line added", other: "{count} lines added" }));
  }
  if (removed !== null) {
    parts.push(`${formatNumber(removed)} removed`);
  }
  return parts.join(", ");
}

// Rename and permission (rules 34 and 35)
export const RENAMED_UNCHANGED = "Renamed, content unchanged";
export const NO_TEXT_CHANGE = "There is nothing to show for this file.";
export const modeOnly = (executable: boolean): string =>
  `Only the permission changes: ${executable ? "becomes executable" : "stops being executable"}`;
export const modeToo = (executable: boolean): string =>
  `The permission changes too: ${executable ? "becomes executable" : "stops being executable"}`;

// Line endings (rule 33)
const ENDING: Record<LineEnding, string> = { lf: "LF", crlf: "CRLF", mixed: "mixed" };
export const onlyLineEndings = (from: LineEnding, to: LineEnding): string =>
  `Only line endings change (${ENDING[from]} to ${ENDING[to]})`;

// Binary, link, submodule (rule 36)
export const BINARY = "Binary file, not shown";
export const SYMLINK = "Symbolic link, not followed";
export const symlinkBefore = (target: string): string => `Before: ${target}`;
export const symlinkAfter = (target: string): string => `After: ${target}`;
export const submodule = (oldCommit: string | null, newCommit: string | null): string => {
  if (oldCommit !== null && newCommit !== null) {
    return `Submodule moves from ${shortSha(oldCommit)} to ${shortSha(newCommit)}`;
  }
  if (newCommit !== null) {
    return `Submodule added at ${shortSha(newCommit)}`;
  }
  if (oldCommit !== null) {
    return `Submodule removed, it was at ${shortSha(oldCommit)}`;
  }
  return "Submodule";
};

/** The size of each side: "Before: 12.0 KB. After: 14.0 KB."; a side that is not there is left out. */
export function sizes(old: number | null, now: number | null): string {
  const parts: string[] = [];
  if (old !== null) {
    parts.push(`Before: ${formatFileSize(old)}.`);
  }
  if (now !== null) {
    parts.push(`After: ${formatFileSize(now)}.`);
  }
  return parts.join(" ");
}

// Too large (rule 38)
export const TOO_LARGE = "Too large to show";
export const TOO_LARGE_LINES = "The file has too many changed lines to show here.";
export const TOO_LARGE_SIZE = "A version of this file is over 1 MB.";
export const TOO_LARGE_PREVIEW = "The preview cannot keep this file's contents.";
export const changedLines = (added: number | null, removed: number | null): string =>
  added === null || removed === null ? "" : `${formatNumber(added)} lines added, ${formatNumber(removed)} removed.`;

// Unavailable (rule 45)
export const UNAVAILABLE = "Changes unavailable";
export const UNAVAILABLE_REASON: Record<DiffUnavailableReason, string> = {
  no_recorded_commit: "Briareu did not record a commit for this result.",
  commit_missing: "The repository no longer has the commit that holds this result.",
  repository_missing: "The repository is not at its recorded location any more.",
  uncommitted_gone: "The uncommitted files left with the worker's folder.",
  outside_folder: "This file is outside the folders Briareu may read.",
};
/** Above a manual worker's diff whose uncommitted files are gone (rule 44). */
export const UNCOMMITTED_GONE_NOTE =
  "This worker's uncommitted files are no longer available. The changes shown are the work committed on its branch.";

// Text notes (rules 38 and 39)
export const REPLACED_NOTE = "Some characters cannot be shown and appear as a replacement mark.";
export const cutNote = (count: number): string =>
  formatPlural(count, {
    one: "{count} long line is shortened to 2,000 characters.",
    other: "{count} long lines are shortened to 2,000 characters.",
  });
export const OLD_NO_NEWLINE = "No newline at the end of the old version";
export const NEW_NO_NEWLINE = "No newline at the end of the new version";

export const foldLabel = (count: number): string =>
  formatPlural(count, { one: "{count} unchanged line", other: "{count} unchanged lines" });

// Line prefixes for assistive technology (rule 50)
export const SPOKEN_ADDED = (line: number | null): string => `Added, line ${spokenNumber(line)}:`;
export const SPOKEN_REMOVED = (line: number | null): string => `Removed, line ${spokenNumber(line)}:`;
export const SPOKEN_CONTEXT = (line: number | null): string => `Unchanged, line ${spokenNumber(line)}:`;
export const SPOKEN_MARKER = (line: number | null): string =>
  `Conflict marker Briareu adds, line ${spokenNumber(line)}:`;
const spokenNumber = (line: number | null): string => (line === null ? "unknown" : String(line));

/** "Change 2 of 5, lines 40 to 61". */
export function spokenBlock(index: number, total: number, from: number | null, to: number | null): string {
  const where =
    from === null || to === null ? "" : from === to ? `, line ${String(from)}` : `, lines ${String(from)} to ${String(to)}`;
  return `${changePosition(index, total)}${where}`;
}

// File list
export const KIND_WORDS = {
  added: { letter: "A", word: "Added" },
  modified: { letter: "M", word: "Modified" },
  deleted: { letter: "D", word: "Deleted" },
  renamed: { letter: "R", word: "Renamed" },
  type_changed: { letter: "T", word: "Type changed" },
  conflict: { letter: "C", word: "Conflict" },
  unchanged: { letter: "=", word: "Already in your folder" },
} as const;

// Open folder failures (the shell's codes, `lib/bridge.ts`)
export const OPEN_FOLDER_FAILED: Record<"not_found" | "missing" | "open_failed" | "error", string> = {
  not_found: "Briareu does not know that folder.",
  missing: "That folder no longer exists.",
  open_failed: "The folder could not be opened.",
  error: "The folder could not be opened.",
};

// Changes dialog
export const CHANGES_CLOSE = "Close";
