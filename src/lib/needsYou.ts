// What waits for the user in a leader orchestration (spec 10 and the design review decisions):
// the items, their order, and which of them are new between two `needs_user` values. Pure, and
// free of copy.

import type { LeaderAction } from "../bindings/LeaderAction";
import type { NeedsUser } from "../bindings/NeedsUser";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { QuestionView } from "../bindings/QuestionView";
import type { ReviewSummaryView } from "../bindings/ReviewSummaryView";

/** The identity of an item, without the rows: enough to tell whether it is new. */
export type NeedsKey =
  | { kind: "leader"; action: LeaderAction; key: string }
  | { kind: "plan"; version: number; key: string }
  | { kind: "question"; ref: string; key: string }
  | { kind: "summary"; summaryId: string; key: string };

/** An item with the row it stands for; the row is `null` until the store holds it. */
export type NeedsYouItem =
  | { kind: "leader"; action: LeaderAction; key: string }
  | { kind: "plan"; version: number; plan: PlanVersionView | null; replan: boolean; key: string }
  | { kind: "question"; ref: string; question: QuestionView | null; key: string }
  | { kind: "summary"; summaryId: string; summary: ReviewSummaryView | null; key: string };

/**
 * The items of a `needs_user`, in the order of the design review: the leader stopped or
 * interrupted, the plan or replan, the open questions oldest first (as the core lists them),
 * the final summary.
 */
export function needsKeys(needs: NeedsUser): NeedsKey[] {
  const keys: NeedsKey[] = [];
  if (needs.leader_action !== null) {
    keys.push({ kind: "leader", action: needs.leader_action, key: `leader:${needs.leader_action}` });
  }
  if (needs.plan_version !== null) {
    keys.push({ kind: "plan", version: needs.plan_version, key: `plan:${String(needs.plan_version)}` });
  }
  for (const ref of needs.questions) {
    keys.push({ kind: "question", ref, key: `question:${ref}` });
  }
  if (needs.review !== null) {
    keys.push({ kind: "summary", summaryId: needs.review, key: `summary:${needs.review}` });
  }
  return keys;
}

/**
 * The items of `next` that `previous` did not have: what a notification is for. `null` means
 * nothing was known before (every item is new); callers skip the very first reading of an
 * orchestration so that what already waited at start-up does not notify.
 */
export function newNeedsItems(previous: NeedsUser | null, next: NeedsUser): NeedsKey[] {
  const known = new Set(previous === null ? [] : needsKeys(previous).map((item) => item.key));
  return needsKeys(next).filter((item) => !known.has(item.key));
}
