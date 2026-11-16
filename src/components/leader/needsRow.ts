// One Needs-you item as a line: its dot, title, words and the action that deals with it. Shared by
// the inbox of the orchestration view and Home's card.

import type { NeedsYouItem } from "../../lib/needsYou";
import { A_WORKER, DISMISS, NOTICE_UNKNOWN, NOTICE_UNKNOWN_TEXT, SHOW } from "../apply/messages";
import { noticeContent } from "../apply/noticeContent";
import { formatNumber } from "../../lib/format";
import type { DotKind } from "../../ui/Dot";
import { replanNeedsText } from "../plan/messages";
import {
  ACTION_ANSWER,
  ACTION_RESTART,
  ACTION_RESUME,
  ACTION_REVIEW,
  askText,
  LEADER_INTERRUPTED,
  LEADER_INTERRUPTED_TEXT,
  LEADER_STOPPED,
  LEADER_STOPPED_TEXT,
  PLAN_TITLE,
  planText,
  QUESTION_UNKNOWN,
  REPLAN_TITLE,
  summaryText,
  SUMMARY_TITLE,
  THE_LEADER,
} from "./messages";

export type ActionKind = "restart" | "review" | "summary" | "answer" | "open" | "dismiss";

export interface RowModel {
  dot: DotKind;
  title: string;
  text: string | null;
  /** When the user was asked; the row says how long it has waited. */
  since: number | null;
  action: { label: string; kind: ActionKind };
}

/** One item as a collapsed row: what it is, and the action that deals with it. */
export function rowOf(item: NeedsYouItem, who: (workerId: string) => string = () => A_WORKER): RowModel {
  switch (item.kind) {
    case "leader":
      return item.action === "resume"
        ? { dot: "warning", title: LEADER_INTERRUPTED, text: LEADER_INTERRUPTED_TEXT, since: null, action: { label: ACTION_RESUME, kind: "restart" } }
        : { dot: "danger", title: LEADER_STOPPED, text: LEADER_STOPPED_TEXT, since: null, action: { label: ACTION_RESTART, kind: "restart" } };
    case "plan":
      return {
        dot: "accent",
        title: item.replan ? REPLAN_TITLE : PLAN_TITLE,
        text: (item.replan && item.plan?.diff != null ? replanNeedsText(item.plan.diff) : "") || planText(formatNumber(item.version)),
        since: null,
        action: { label: ACTION_REVIEW, kind: "review" },
      };
    case "question": {
      const asker = item.question?.asked_by;
      if (item.question === null || asker === undefined) {
        return { dot: "accent", title: THE_LEADER, text: QUESTION_UNKNOWN, since: null, action: { label: ACTION_ANSWER, kind: "answer" } };
      }
      if (item.origin !== null) {
        // The leader forwards a worker's question: the row names the worker's subtask, as board.html draws it.
        return {
          dot: "accent",
          title: item.origin.asked_by.subtask_title ?? THE_LEADER,
          text: askText(item.question.question),
          since: item.question.created_at,
          action: { label: ACTION_ANSWER, kind: "answer" },
        };
      }
      const worker = asker.role === "worker";
      return {
        dot: worker ? "waiting" : "accent",
        title: worker ? (asker.subtask_title ?? THE_LEADER) : THE_LEADER,
        text: askText(item.question.question),
        since: item.question.created_at,
        action: { label: ACTION_ANSWER, kind: "answer" },
      };
    }
    case "summary":
      return {
        dot: "accent",
        title: SUMMARY_TITLE,
        text: item.summary === null ? null : summaryText(formatNumber(item.summary.round)),
        since: null,
        action: { label: ACTION_REVIEW, kind: "summary" },
      };
    case "notice": {
      if (item.notice === null) {
        return { dot: "idle", title: NOTICE_UNKNOWN, text: NOTICE_UNKNOWN_TEXT, since: null, action: { label: DISMISS, kind: "dismiss" } };
      }
      const content = noticeContent(item.notice, who(item.notice.worker_id));
      return {
        dot: content.dot,
        title: content.title,
        text: content.rowText,
        since: null,
        action: content.detail ? { label: SHOW, kind: "open" } : { label: DISMISS, kind: "dismiss" },
      };
    }
  }
}
