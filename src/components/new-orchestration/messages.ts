// The wording of the form's errors. Copy lives in components, not in lib: this file is where a
// translation will hook in. The core's validation messages are English sentences of its own
// ("must not be empty"); they are shown after the field's name, as one string per field.

import type { ApiError } from "../../bindings/ApiError";
import type { SandboxSupport } from "../../bindings/SandboxSupport";
import { offerOf } from "../../lib/firstCommit";
import { formatNumber } from "../../lib/format";

const FIELD_LABELS: readonly (readonly [RegExp, string])[] = [
  [/^goal$/, "Goal"],
  [/^repo_path$/, "Repository"],
  [/^tasks\[\d+\]\.title$/, "Title"],
  [/^tasks\[\d+\]\.brief$/, "Brief"],
  [/^concurrency$/, "Parallel"],
  [/^(leader\.)?model$/, "Model"],
  [/^leader\.provider$/, "Leader"],
  [/^allowed_commands\[\d+\]$/, "Command"],
  [/^allowed_commands$/, "Allowlist"],
];

/**
 * Words a field error for people: the core's messages read as "<field> <message>", and its
 * `tasks[2]` paths become "subtask 3".
 */
export function describeError(field: string, message: string, mode: "leader" | "manual" = "leader"): string {
  if (field === "tasks") {
    return message.startsWith("needs at least") ? "Add at least one subtask." : `Subtasks ${message}`;
  }
  const label = field === "goal" && mode === "manual" ? "Name" : (FIELD_LABELS.find(([pattern]) => pattern.test(field))?.[1] ?? "Value");
  const text = message.replace(/tasks\[(\d+)\]/g, (_, index: string) => `subtask ${String(Number(index) + 1)}`);
  return `${label} ${text}`;
}

/** What the repository field says about a folder the check refused (rules 2, 58 and 59). */
export type RepositoryRefusal =
  /** A problem with the value itself: drawn as the field's error. */
  | { kind: "error"; text: string }
  /**
   * The folder is not usable yet, said as a quiet warning line. `offer` is set when the first commit
   * can be made right here (the action sits beside the sentence); `root` is the folder a `{root}`
   * placeholder of `text` stands for.
   */
  | { kind: "state"; text: string; root: string | null; offer: { folder: string } | null };

export const REPOSITORY_NOT_GIT_YET = "This folder is not a git repository yet.";
export const REPOSITORY_NO_COMMITS_YET = "This repository has no commits yet.";
/** `{root}` is the top folder of the repository the folder is inside. */
export const REPOSITORY_INSIDE_EMPTY =
  "This folder is inside the git repository at {root}, which has no commits yet. Choose that folder to make its first commit.";
export const REPOSITORY_PROTECTED = "Briareu does not make a repository of this folder. Choose your project's folder.";
export const REPOSITORY_ROOT_PLACEHOLDER = "{root}";
export const MAKE_FIRST_COMMIT = "Make the first commit...";
export const START_NEEDS_FIRST_COMMIT = "Make the first commit to start";
export const NEEDS_FIRST_COMMIT = "Make the first commit of this folder.";
export const NEEDS_REPOSITORY = "Choose a repository that git accepts.";
export const CHECKING_REPOSITORY = "Checking the repository...";
/** Rule 22: under the repository field, always. */
export const REPOSITORY_NOTE =
  "Agents work in isolated copies. Their accepted work reaches this folder when you apply it, never as a commit.";

/**
 * The refusal in plain words. `repo_not_git` and `repo_no_commits` carry the offer of rules 58 and
 * 59; without one they keep today's sentence as an error. The core's own message is the fallback
 * for other codes.
 */
export function describeRefusal(error: ApiError): RepositoryRefusal {
  switch (error.code) {
    case "repo_not_found":
      return { kind: "error", text: "This folder does not exist." };
    case "repo_not_git":
    case "repo_no_commits": {
      const noCommits = error.code === "repo_no_commits";
      const offer = offerOf(error);
      if (offer?.kind === "offered") {
        return {
          kind: "state",
          text: noCommits ? REPOSITORY_NO_COMMITS_YET : REPOSITORY_NOT_GIT_YET,
          root: null,
          offer: { folder: offer.folder },
        };
      }
      if (offer?.kind === "inside_repository") {
        return { kind: "state", text: REPOSITORY_INSIDE_EMPTY, root: offer.root, offer: null };
      }
      if (offer?.kind === "protected_folder") {
        return { kind: "state", text: REPOSITORY_PROTECTED, root: null, offer: null };
      }
      return {
        kind: "error",
        text: noCommits ? REPOSITORY_NO_COMMITS_YET : "This folder is not a git repository.",
      };
    }
    case "repo_bare":
      return { kind: "error", text: "This is a bare repository, which has no working tree. Choose a normal clone." };
    case "git_unavailable":
      return { kind: "error", text: "Git could not be run on this machine. Install git and try again." };
    default:
      return { kind: "error", text: `The repository could not be checked: ${error.message}` };
  }
}

/** The toast after the first commit (rule 75). `commit` is the short id, `files` the count. */
export function firstCommitMade(branch: string, commit: string, files: number): string {
  return files === 1
    ? `First commit made on ${branch}: ${commit}, 1 file`
    : `First commit made on ${branch}: ${commit}, ${formatNumber(files)} files`;
}
export const FIRST_COMMIT_ALREADY_THERE = "This folder already has a commit";

// --- The leader's check line (decided after step 17 of phase 2a) ---

/** The chosen leader CLI was not found on this machine. */
export const leaderNotFound = (label: string): string => `${label} not found. Install it, then check again.`;
/** The chosen leader CLI is installed but cannot attach Briareu's tools. */
export const leaderWithoutTools = (label: string): string => `${label} cannot use Briareu's tools, so it cannot lead.`;
export const leaderChecking = (label: string): string => `Looking for ${label}...`;
export const LEADER_CHECK_AGAIN = "Check again";
export const LEADER_CHECK_FAILED = "Could not check for the leader CLI.";

// --- Permission settings (rules 2c and 2d, decisions 1 and 2) ---

export const SKIP_PROMPTS_LABEL = "Let workers skip permission prompts";
export const SKIP_PROMPTS_WHAT =
  "Everything runs without asking, except the git commands Briareu blocks and writes outside the worktree.";
/** Said in the leader form only: the leader itself never skips prompts. */
export const SKIP_PROMPTS_NEVER_LEADER = "Never the leader.";
export const SKIP_PROMPTS_LIMIT =
  "Blocking works on the commands an agent asks to run. A script or another tool that reaches the same effect is not caught.";
export const GIT_REMOTES_LABEL = "Let agents use git remotes";
export const GIT_REMOTES_WHAT =
  "Off by default. Lets push, pull, fetch, clone and remote changes follow the permissions above, and shows each one in Needs you. Git commands aimed at other folders or branches stay blocked.";

/** Why the skip-prompts switch is disabled, and what to do about it (decision 1). */
export function sandboxReason(sandbox: SandboxSupport): { reason: string; advice: string | null } | null {
  switch (sandbox.kind) {
    case "available":
      return null;
    case "unsupported_platform":
      return { reason: "Not available on Windows", advice: null };
    case "missing": {
      const both = sandbox.packages.length !== 1;
      const name = sandbox.packages[0] === "bwrap" ? "bubblewrap" : (sandbox.packages[0] ?? "");
      return {
        reason: "Needs bubblewrap and socat",
        advice: both
          ? "Linux only. Install both, then open this form again."
          : `Linux only. Install ${name}, then open this form again.`,
      };
    }
  }
}
