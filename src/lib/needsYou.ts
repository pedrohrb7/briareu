// What waits for the user in a leader orchestration (spec 10 and the design review decisions):
// the items, their order, and which of them are new between two `needs_user` values. Pure, and
// free of copy.

import type { LeaderAction } from "../bindings/LeaderAction";
import type { NeedsUser } from "../bindings/NeedsUser";
import type { NoticeId } from "../bindings/NoticeId";
import type { NoticeKind } from "../bindings/NoticeKind";
import type { NoticeView } from "../bindings/NoticeView";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { QuestionView } from "../bindings/QuestionView";
import type { ReviewSummaryView } from "../bindings/ReviewSummaryView";

/** The identity of an item, without the rows: enough to tell whether it is new. */
export type NeedsKey =
  | { kind: "leader"; action: LeaderAction; key: string }
  | { kind: "plan"; version: number; replan: boolean; key: string }
  | { kind: "question"; ref: string; key: string }
  | { kind: "summary"; summaryId: string; key: string }
  /** `notice` is `null` while the rows of the orchestration are not held: only their number is known. */
  | { kind: "notice"; noticeId: NoticeId | null; noticeKind: NoticeKind | null; key: string };

/** An item with the row it stands for; the row is `null` until the store holds it. */
export type NeedsYouItem =
  | { kind: "leader"; action: LeaderAction; key: string }
  | { kind: "plan"; version: number; plan: PlanVersionView | null; replan: boolean; key: string }
  | { kind: "question"; ref: string; question: QuestionView | null; origin: QuestionView | null; key: string }
  | { kind: "summary"; summaryId: string; summary: ReviewSummaryView | null; key: string }
  | { kind: "notice"; noticeId: NoticeId | null; notice: NoticeView | null; key: string };

/**
 * Whether a plan version is a change to an approved plan (a replan) and not the first plan. The one
 * rule of the inbox, Activity and the notifications: the row's `based_on`; while the row is not
 * held, whether a plan was approved already. Without the plans of the orchestration at all (its
 * detail was never loaded) only the version number is left to go by.
 */
export function isReplan(plans: readonly PlanVersionView[] | undefined, version: number): boolean {
  if (plans === undefined) {
    return version > 1;
  }
  const plan = plans.find((candidate) => candidate.version === version);
  return plan === undefined ? plans.some((candidate) => candidate.status === "approved") : plan.based_on !== null;
}

/**
 * The open question the leader asked the user to forward a worker's question, `null` when it was
 * not forwarded (or the user answered it already and the leader is passing the answer on).
 */
export function forwardOf(questions: readonly QuestionView[], workerQuestionId: string): QuestionView | null {
  return questions.find((candidate) => candidate.forwards_question_id === workerQuestionId && candidate.state === "open") ?? null;
}

/** The notices nobody dismissed, oldest first, as the rows of a detail hold them. */
export function openNotices(notices: readonly NoticeView[]): NoticeView[] {
  return notices.filter((notice) => notice.dismissed_at === null);
}

/**
 * The notice items of a `needs_user`: `needs.notices` of them (the summary is the truth for how many
 * wait, and it is always held), each with the row of `open` (oldest first) when held. Notices
 * the rows do not hold yet get a placeholder key by position, so the count is right before the
 * detail loads; rows the count does not include (a dismissal the summary has not reached) are left out.
 */
function noticeKeys(needs: NeedsUser, open: readonly NoticeView[] | undefined): NeedsKey[] {
  const keys: NeedsKey[] = [];
  for (let index = 0; index < needs.notices; index += 1) {
    const row = open?.[index];
    keys.push(
      row === undefined
        ? { kind: "notice", noticeId: null, noticeKind: null, key: `notice:unread:${String(index + 1)}` }
        : { kind: "notice", noticeId: row.id, noticeKind: row.kind, key: `notice:${row.id}` },
    );
  }
  return keys;
}

/**
 * The items of a `needs_user`, in the order of the design review: the leader stopped or
 * interrupted, the plan or replan, the open questions oldest first (as the core lists them),
 * the final summary, then the notices (they stay after the work is done) oldest first. `notices`
 * are the open ones of the orchestration's detail, when it is held.
 */
export function needsKeys(needs: NeedsUser, plans?: readonly PlanVersionView[], notices?: readonly NoticeView[]): NeedsKey[] {
  const keys: NeedsKey[] = [];
  if (needs.leader_action !== null) {
    keys.push({ kind: "leader", action: needs.leader_action, key: `leader:${needs.leader_action}` });
  }
  if (needs.plan_version !== null) {
    keys.push({ kind: "plan", version: needs.plan_version, replan: isReplan(plans, needs.plan_version), key: `plan:${String(needs.plan_version)}` });
  }
  for (const ref of needs.questions) {
    keys.push({ kind: "question", ref, key: `question:${ref}` });
  }
  if (needs.review !== null) {
    keys.push({ kind: "summary", summaryId: needs.review, key: `summary:${needs.review}` });
  }
  keys.push(...noticeKeys(needs, notices === undefined ? undefined : openNotices(notices)));
  return keys;
}

/**
 * The items of `next` that `previous` did not have: what a notification is for. `null` means
 * nothing was known before (every item is new); callers skip the very first reading of an
 * orchestration so that what already waited at start-up does not notify. A `needs_user` carries
 * the number of notices, not their identity: with the open notice rows held before
 * (`previousNotices`) and now (`notices`), the new ones are those whose id was not there; without
 * both, they are the ones beyond the previous count (the newest of `next`). A dismissal never notifies.
 */
export function newNeedsItems(
  previous: NeedsUser | null,
  next: NeedsUser,
  plans?: readonly PlanVersionView[],
  notices?: readonly NoticeView[],
  previousNotices?: readonly NoticeView[],
): NeedsKey[] {
  const known = new Set(previous === null ? [] : needsKeys({ ...previous, notices: 0 }).map((item) => item.key));
  const items = needsKeys(next, plans, notices);
  const fresh = items.filter((item) => item.kind !== "notice" && !known.has(item.key));
  const noticeItems = items.filter((item) => item.kind === "notice");
  let newNotices: NeedsKey[];
  if (previous !== null && previousNotices !== undefined && notices !== undefined) {
    const before = new Set(openNotices(previousNotices).map((row) => row.id));
    newNotices = noticeItems.filter((item) => item.noticeId !== null && !before.has(item.noticeId));
  } else {
    const added = Math.max(0, next.notices - (previous?.notices ?? 0));
    newNotices = noticeItems.slice(next.notices - added);
  }
  return [...fresh, ...newNotices];
}
