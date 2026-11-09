// What each row of the plan review says: the words of its Runs and Change columns and the notes
// under it. Pure; the copy comes from messages.ts.

import type { PlanDiff } from "../../bindings/PlanDiff";
import type { PlanField } from "../../bindings/PlanField";
import type { PlanSubtaskView } from "../../bindings/PlanSubtaskView";
import type { SubtaskView } from "../../bindings/SubtaskView";
import { formatCommaList, formatNumber } from "../../lib/format";
import { dependencyLabel, diffRef, type DraftRow } from "./draft";
import {
  CHANGE_ACCEPTED,
  CHANGE_ADDED,
  CHANGE_RERUN,
  CHANGE_UNCHANGED,
  changedText,
  REF_NEW,
  runningRestart,
  runsAfter,
  runsAfterOne,
  RUNS_AT_ONCE,
} from "./messages";

export type ReviewMode = "plan" | "replan";

export interface RowContext {
  mode: ReviewMode;
  rows: readonly DraftRow[];
  /** What the replan changes against the approved plan; `null` for a first plan. */
  diff: PlanDiff | null;
  /** The subtasks of the orchestration by ref, for their progress. */
  subtasks: ReadonlyMap<string, SubtaskView>;
  /** The approved plan's subtasks by ref, for the old briefs. */
  basis: ReadonlyMap<string, PlanSubtaskView>;
}

/** What a dependency is called where there is room for it: "1 Export endpoint" in the plan, "s1" in a replan. */
export function dependencyName(ctx: RowContext, key: string): string {
  const label = dependencyLabel(ctx.rows, key, ctx.mode);
  const title = ctx.rows.find((row) => row.key === key)?.title ?? "";
  return ctx.mode === "plan" && title.trim() !== "" ? `${label} ${title.trim()}` : label;
}

/** The Runs column: "at once", "after 1 Export endpoint" (one dependency in the plan), "after 1, 3". */
export function runsText(row: DraftRow, ctx: RowContext): string {
  const labels = row.dependsOn.map((key) => dependencyLabel(ctx.rows, key, ctx.mode));
  const [only] = row.dependsOn;
  if (only === undefined) {
    return RUNS_AT_ONCE;
  }
  if (labels.length === 1 && ctx.mode === "plan") {
    return runsAfterOne(labels[0] ?? only, ctx.rows.find((candidate) => candidate.key === only)?.title.trim() ?? "");
  }
  return runsAfter(formatCommaList(labels));
}

export type ChangeKind = "accepted" | "unchanged" | "added" | "changed";

export interface Change {
  kind: ChangeKind;
  /** The words of the Change column, one per line. */
  words: string[];
  /** A line under the row: a running worker the change restarts. */
  note: string | null;
  /** The brief before the change, when the brief is what changed. */
  oldBrief: string | null;
}

/** The fields that change what a running worker was told to do. */
const RESTARTING: readonly PlanField[] = ["title", "brief", "provider", "model"];

export function changeOf(row: DraftRow, ctx: RowContext): Change {
  const ref = diffRef(row);
  const diff = ctx.diff;
  if (diff?.added.some((added) => added.ref === ref) === true) {
    return { kind: "added", words: [CHANGE_ADDED], note: null, oldBrief: null };
  }
  const changed = diff?.changed.find((change) => change.ref === ref);
  const again = diff?.rerun.some((rerun) => rerun.ref === ref) === true;
  if (changed !== undefined || again) {
    const fields = changed?.fields ?? [];
    const subtask = row.ref === null ? undefined : ctx.subtasks.get(row.ref);
    const restarts = subtask?.status === "active" && fields.some((field) => RESTARTING.includes(field));
    return {
      kind: "changed",
      words: [...(changed === undefined ? [] : [changedText(fields)]), ...(again ? [CHANGE_RERUN] : [])],
      note: restarts ? runningRestart(String(subtask.attempts + 1)) : null,
      oldBrief: fields.includes("brief") ? (ctx.basis.get(ref)?.brief ?? null) : null,
    };
  }
  const subtask = row.ref === null ? undefined : ctx.subtasks.get(row.ref);
  return subtask?.status === "accepted"
    ? { kind: "accepted", words: [CHANGE_ACCEPTED], note: null, oldBrief: null }
    : { kind: "unchanged", words: [CHANGE_UNCHANGED], note: null, oldBrief: null };
}

/** The first column: the position in a plan; the ref in a replan, "new" for a subtask it adds. */
export function indexLabel(row: DraftRow, position: number, change: Change | null): string {
  if (change === null) {
    return formatNumber(position);
  }
  return change.kind === "added" || row.ref === null ? REF_NEW : row.ref;
}
