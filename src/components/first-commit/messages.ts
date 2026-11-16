// Copy of the first commit dialog (plan addendum 2026-11-15, rules 58 to 79; spec Design 17.10).
// Whole sentences in one place (src/CLAUDE.md); numbers arrive as numbers and are formatted here.
// A backticked word is drawn as code by `Marked`.

import type { FirstCommitFailure } from "../../bindings/FirstCommitFailure";
import type { FirstCommitBlocker } from "../../bindings/FirstCommitBlocker";
import type { FirstCommitPreview } from "../../bindings/FirstCommitPreview";
import type { FlagKind } from "../../bindings/FlagKind";
import type { FirstCommitStage } from "../../bindings/FirstCommitStage";
import type { IdentityError } from "../../lib/firstCommit";
import { formatClockShort, formatNumber, formatPlural } from "../../lib/format";
import { formatEntrySize } from "./firstCommitModel";

// --- Frame ------------------------------------------------------------------------------------

export const TITLE = "Make the first commit";
export const CANCEL = "Cancel";
export const REFRESH = "Refresh";
export const TRY_AGAIN = "Try again";

export const READING = "Reading the folder";
export const READING_NOTE = "Briareu asks git what it would add. Nothing is written yet.";
export const COMMITTING = "Making the first commit";
export const COMMITTING_NOTE =
  "It finishes, or the folder keeps no commit. Your files are not touched. This can take a while if a hook or signing runs.";

// --- Preview ----------------------------------------------------------------------------------

export const WILL_INIT = "Briareu will run `git init` here and make the first commit.";
export const WILL_COMMIT = "Briareu will make the first commit of this repository.";
export const FOLDER = "Folder";
export const BRANCH = "Branch";
export const MESSAGE = "Message";

export const NAME = "Name";
export const EMAIL = "Email";
export const IDENTITY_NOTE = "Used for this commit only. To set them for every commit, use git config.";

export const NAME_ERRORS: Record<IdentityError, string> = {
  empty: "Enter a name.",
  control: "The name must be one line.",
  angle_bracket: "The name cannot contain < or >.",
  space: "The name cannot contain spaces.",
};
export const EMAIL_ERRORS: Record<IdentityError, string> = {
  empty: "Enter an email address.",
  control: "The email must be one line.",
  angle_bracket: "The email cannot contain < or >.",
  space: "The email cannot contain spaces.",
};

export const NO_GITIGNORE = "No .gitignore in this folder: every file goes into the commit";
export const NESTED_LEFT_OUT = "Has its own git repository: left out";
export const TREE_LABEL = "Files that go into the first commit";

export const asOf = (time: number): string => `As of ${formatClockShort(time)}`;

export const summaryLead = (files: number, bytes: number): string =>
  `${formatPlural(files, { one: "{count} file", other: "{count} files" })}, ${formatEntrySize(bytes)}`;

export const stagedIncluded = (count: number): string =>
  formatPlural(count, { one: "{count} file you already staged is included", other: "{count} files you already staged are included" });

export const changedSincePreview = (preview: FirstCommitPreview): string =>
  preview.action === "init_and_commit"
    ? "The folder changed since the preview. Nothing was done, not even `git init`. This is the folder now: check it again."
    : "The folder changed since the preview. Nothing was done. This is the folder now: check it again.";

/** Nothing would be committed: `folder_empty` tells an empty folder from one whose every file is ignored (spec Design 17.10). */
export const emptyFolder = (preview: FirstCommitPreview): string =>
  preview.folder_empty
    ? "This folder is empty: the first commit will hold no files. Agents start from nothing."
    : "Every file in this folder is ignored: the first commit will hold no files. Agents start from nothing.";

export const confirmLabel = (preview: FirstCommitPreview): string =>
  preview.files === 0 ? "Make an empty first commit" : formatPlural(preview.files, { one: "Commit {count} file", other: "Commit {count} files" });

export const CONFIRM_PENDING = "Making the first commit";
export const CHECKED_FILES = "I checked these files";

// --- Check these first -------------------------------------------------------------------------

export const FLAGGED_TITLE = "Check these first";
export const flaggedMore = (count: number): string => `and ${formatNumber(count)} more in the list`;
export const flaggedWhy = (kind: FlagKind): string => {
  switch (kind) {
    case "secret":
      return "May hold a secret";
    case "build_output":
      return "Usually build or dependency output";
    case "large_file":
      return "Over 50 MiB: git hosts warn above 50 MiB, and GitHub refuses files over 100 MiB";
    case "large_commit":
      return "";
  }
};
export const largeCommit = (bytes: number): string => `The commit would hold ${formatEntrySize(bytes)}`;
export const flaggedSize = (files: number, bytes: number, kind: FlagKind): string =>
  kind === "build_output" ? summaryLead(files, bytes) : formatEntrySize(bytes, kind === "large_file");

// --- The entry tree ---------------------------------------------------------------------------

export const TREE_LOADING = "Loading";
export const TREE_EXPIRED = "This preview is out of date. Use Refresh.";
export const TREE_FAILED = "Could not read this folder.";

const KIND_WORDS = { folder: "folder", file: "file", symlink: "link", submodule: "submodule" } as const;
export const entryKind = (kind: keyof typeof KIND_WORDS): string => KIND_WORDS[kind];
export const filesCount = (count: number): string => formatPlural(count, { one: "{count} file", other: "{count} files" });
/** What a screen reader hears after a flagged row's size. */
export const flagReason = (kind: FlagKind): string => {
  switch (kind) {
    case "secret":
      return "may hold a secret";
    case "build_output":
      return "usually build or dependency output";
    case "large_file":
      return "over 50 MiB";
    case "large_commit":
      return "";
  }
};

// --- Failures ----------------------------------------------------------------------------------

export const OUTPUT = "Output";
export const OUTPUT_LABEL = "Output of git and the hooks";

const STAGE_LEAD: Record<FirstCommitStage, string> = {
  read: "Briareu could not read the folder.",
  init: "Git could not make a repository here.",
  stage: "Git could not stage the files.",
  commit: "A hook, signing or git stopped the commit.",
  hook_changed_files: "A hook of yours changed the files.",
  verify: "Briareu could not check the commit it made.",
};

/** The reason in plain words, then what is safe: the lead (bold), the rest, and what `git init` left. */
export function failureText(failure: FirstCommitFailure): { lead: string; rest: string } {
  const safe =
    failure.stage === "hook_changed_files"
      ? "Briareu removed its commit, so nothing is committed. Your files were not touched."
      : "Nothing was committed. Your files were not touched.";
  const initialized = failure.initialized ? " `git init` already ran here, so this folder is now a repository with no commits." : "";
  return { lead: STAGE_LEAD[failure.stage], rest: `${safe}${initialized}` };
}

export const BLOCKED: Record<FirstCommitBlocker["kind"], string> = {
  has_commits: "This folder already has a commit.",
  inside_repository: "This folder is inside another git repository. Choose that repository's folder.",
  protected_folder: "Briareu does not make a repository of this folder. Choose your project's folder.",
  bare_repository: "This is a bare git repository: it has no files to commit.",
};
export const EXPIRED = "The preview is out of date. Try again to read the folder once more.";
export const UNKNOWN_PROBLEM = "Briareu could not make the first commit.";
