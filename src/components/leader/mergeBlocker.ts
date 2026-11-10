// A merge blocker in words (completed.html): what stops the merge into the user's branch and what
// to do about it.

import type { MergeBlocker } from "../../bindings/MergeBlocker";
import { formatPlural, joinFacts } from "../../lib/format";
import type { NoticeTone } from "../../ui/Notice";
import { DETACHED_START, MERGE_BLOCKERS, NOTHING_CHANGED } from "./messages";

export interface BlockerText {
  tone: NoticeTone;
  title: string;
  /** Paths or names, in the monospace line under the title. */
  mono: string | null;
  help: string | null;
}

/** A blocker in words: what stops the merge and what to do about it. */
export function blockerText(blocker: MergeBlocker, branch: string): BlockerText {
  switch (blocker.kind) {
    case "dirty_tree":
      return {
        tone: "warning",
        title: MERGE_BLOCKERS.dirtyTitle(branch, formatPlural(blocker.count, MERGE_BLOCKERS.dirtyCount)),
        mono: blocker.paths.length === 0 ? null : joinFacts(blocker.paths),
        help: `${MERGE_BLOCKERS.dirtyHelp} ${NOTHING_CHANGED}`,
      };
    case "branch_not_checked_out":
      return {
        tone: "warning",
        title: MERGE_BLOCKERS.notCheckedOutTitle(branch),
        mono: null,
        help: blocker.current === null ? MERGE_BLOCKERS.notCheckedOutDetached : MERGE_BLOCKERS.notCheckedOutCurrent(blocker.current),
      };
    case "repo_missing":
      return { tone: "danger", title: MERGE_BLOCKERS.repoMissing, mono: null, help: MERGE_BLOCKERS.repoMissingHelp };
    case "orchestration_branch_missing":
      return { tone: "danger", title: MERGE_BLOCKERS.branchMissing, mono: null, help: null };
    case "orchestration_branch_changed":
      return { tone: "warning", title: MERGE_BLOCKERS.branchChanged, mono: null, help: MERGE_BLOCKERS.branchChangedHelp };
    case "not_completed":
      return { tone: "info", title: MERGE_BLOCKERS.notCompleted, mono: null, help: null };
    case "already_merged":
      return { tone: "info", title: MERGE_BLOCKERS.alreadyMerged, mono: null, help: null };
    case "detached_start":
      return { tone: "info", title: DETACHED_START, mono: null, help: null };
  }
}
