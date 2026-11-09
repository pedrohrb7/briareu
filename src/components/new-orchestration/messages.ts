// The wording of the form's errors. Copy lives in components, not in lib: this file is where a
// translation will hook in. The core's validation messages are English sentences of its own
// ("must not be empty"); they are shown after the field's name, as one string per field.

import type { ApiError } from "../../bindings/ApiError";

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

/** The refusal in plain words (rule 2). The core's own message is the fallback for other codes. */
export function describeRefusal(error: ApiError): string {
  switch (error.code) {
    case "repo_not_found":
      return "This folder does not exist.";
    case "repo_not_git":
      return "This folder is not a git repository.";
    case "repo_bare":
      return "This is a bare repository, which has no working tree. Choose a normal clone.";
    case "repo_no_commits":
      return "This repository has no commits yet. Make a first commit, then try again.";
    case "git_unavailable":
      return "Git could not be run on this machine. Install git and try again.";
    default:
      return `The repository could not be checked: ${error.message}`;
  }
}

// --- The leader's check line (decided after step 17 of phase 2a) ---

/** The chosen leader CLI was not found on this machine. */
export const leaderNotFound = (label: string): string => `${label} not found. Install it, then check again.`;
/** The chosen leader CLI is installed but cannot attach Orquestra's tools. */
export const leaderWithoutTools = (label: string): string => `${label} cannot use Orquestra's tools, so it cannot lead.`;
export const leaderChecking = (label: string): string => `Looking for ${label}...`;
export const LEADER_CHECK_AGAIN = "Check again";
export const LEADER_CHECK_FAILED = "Could not check for the leader CLI.";
