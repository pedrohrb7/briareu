// "What happened" on the completed result (completed.html): the user's decisions and the leader's
// milestones, from the rows of the orchestration's detail. Pure; the words come from messages.ts.

import type { CheckView } from "../../bindings/CheckView";
import type { LeaderMessageView } from "../../bindings/LeaderMessageView";
import type { ApplyView } from "../../bindings/ApplyView";
import type { PlanVersionView } from "../../bindings/PlanVersionView";
import type { QuestionView } from "../../bindings/QuestionView";
import type { ReviewSummaryView } from "../../bindings/ReviewSummaryView";
import { formatCommaList, formatList, formatNumber } from "../../lib/format";
import { replanNeedsText } from "../plan/messages";
import { HAPPENED } from "./messages";

export interface TimelineInput {
  plans: readonly PlanVersionView[];
  questions: readonly QuestionView[];
  leaderMessages: readonly LeaderMessageView[];
  checks: readonly CheckView[];
  summaries: readonly ReviewSummaryView[];
  /** Every apply and undo to the user's folder. */
  applies: readonly ApplyView[];
}

export interface TimelineLine {
  key: string;
  at: number;
  text: string;
}

function planLines(plan: PlanVersionView): TimelineLine[] {
  const version = formatNumber(plan.version);
  const change = plan.based_on !== null && plan.diff !== null ? replanNeedsText(plan.diff) : "";
  const lines: TimelineLine[] = [];
  if (plan.author === "leader") {
    lines.push({
      key: `plan-${version}`,
      at: plan.created_at,
      text: plan.based_on === null ? HAPPENED.proposed(version) : HAPPENED.proposedChange(version),
    });
  }
  const decided = plan.decided_at ?? plan.created_at;
  if (plan.status === "approved") {
    const edited = plan.author === "user";
    const text =
      change === ""
        ? edited
          ? HAPPENED.edited(version)
          : HAPPENED.approved(version)
        : edited
          ? HAPPENED.editedChange(version, change)
          : HAPPENED.approvedChange(version, change);
    lines.push({ key: `approved-${version}`, at: decided, text });
  } else if (plan.status === "rejected") {
    lines.push({ key: `rejected-${version}`, at: decided, text: HAPPENED.rejected(version) });
  }
  return lines;
}

function checkLine(check: CheckView): TimelineLine | null {
  if (check.state !== "finished" || check.ended_at === null || check.results.length === 0) {
    return null;
  }
  const failed = check.results.filter((result) => result.exit_code !== 0 || result.timed_out).map((result) => result.command);
  const commands = failed.length > 0 ? failed : check.results.map((result) => result.command);
  const list = formatCommaList(commands);
  const text =
    failed.length > 0
      ? commands.length === 1
        ? HAPPENED.checkFailed(list)
        : HAPPENED.checksFailed(list)
      : commands.length === 1
        ? HAPPENED.checkPassed(list)
        : HAPPENED.checksPassed(list);
  return { key: `check-${check.ref}`, at: check.ended_at, text };
}

/** "s2, s3 and s5": the refs of the subtasks an apply carried, or their titles when they have none. */
function appliedNames(apply: ApplyView): string {
  return formatList(apply.subtasks.map((subtask) => subtask.ref ?? subtask.title));
}

function applyLines(apply: ApplyView): TimelineLine[] {
  const lines: TimelineLine[] = [];
  if (apply.applied_at !== null) {
    lines.push({ key: `apply-${apply.id}`, at: apply.applied_at, text: HAPPENED.applied(appliedNames(apply)) });
  }
  if (apply.undone_at !== null) {
    lines.push({ key: `undo-${apply.id}`, at: apply.undone_at, text: HAPPENED.undidApply(appliedNames(apply)) });
  }
  return lines;
}

/** The lines oldest first; equal times keep the order of the kinds above. */
export function resultTimeline(input: TimelineInput): TimelineLine[] {
  const lines: TimelineLine[] = input.plans.flatMap(planLines);
  for (const question of input.questions) {
    if (question.addressed_to !== "user" || question.answered_by !== "user" || question.answered_at === null) {
      continue;
    }
    const origin = question.forwards_question_id === null ? null : input.questions.find((candidate) => candidate.id === question.forwards_question_id);
    const ref = (origin ?? question).asked_by.subtask_ref;
    lines.push({ key: `answer-${question.ref}`, at: question.answered_at, text: ref === null ? HAPPENED.answeredLeader : HAPPENED.answeredWorker(ref) });
  }
  for (const message of input.leaderMessages) {
    lines.push({ key: `message-${String(message.seq)}`, at: message.created_at, text: HAPPENED.messaged });
  }
  for (const check of input.checks) {
    const line = checkLine(check);
    if (line !== null) {
      lines.push(line);
    }
  }
  for (const summary of input.summaries) {
    const round = formatNumber(summary.round);
    lines.push({ key: `summary-${round}`, at: summary.created_at, text: summary.round === 1 ? HAPPENED.summarySent : HAPPENED.summarySentRound(round) });
    if (summary.decided_at !== null && summary.state !== "pending") {
      lines.push({
        key: `decided-${round}`,
        at: summary.decided_at,
        text: summary.state === "approved" ? HAPPENED.resultApproved : HAPPENED.changesRequested,
      });
    }
  }
  lines.push(...input.applies.flatMap(applyLines));
  return lines
    .map((line, index) => ({ line, index }))
    .sort((a, b) => a.line.at - b.line.at || a.index - b.index)
    .map(({ line }) => line);
}
