import { useId, useState } from "react";

import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { useNow } from "../../hooks/useNow";
import type { NeedsYouItem } from "../../lib/needsYou";
import { formatNumber, formatSpan, SEPARATOR } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot, type DotKind } from "../../ui/Dot";
import { replanNeedsText } from "../plan/messages";
import { useToast } from "../../ui/toastContext";
import styles from "./NeedsYou.module.css";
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
  needsMore,
  NEEDS_LABEL,
  NOT_YET,
  PLAN_TITLE,
  planText,
  QUESTION_UNKNOWN,
  REPLAN_TITLE,
  RESTART_FAILED,
  summaryText,
  SUMMARY_TITLE,
  THE_LEADER,
} from "./messages";

interface RowModel {
  dot: DotKind;
  title: string;
  text: string | null;
  /** When the user was asked; the row says how long it has waited. */
  since: number | null;
  action: { label: string; kind: "restart" | "open" };
}

/** One item as a collapsed row: what it is, and the action that deals with it. */
function rowOf(item: NeedsYouItem): RowModel {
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
        action: { label: ACTION_REVIEW, kind: "open" },
      };
    case "question": {
      const asker = item.question?.asked_by;
      if (item.question === null || asker === undefined) {
        return { dot: "accent", title: THE_LEADER, text: QUESTION_UNKNOWN, since: null, action: { label: ACTION_ANSWER, kind: "open" } };
      }
      if (item.origin !== null) {
        // The leader forwards a worker's question: the row names the worker's subtask, as board.html draws it.
        return {
          dot: "accent",
          title: item.origin.asked_by.subtask_title ?? THE_LEADER,
          text: askText(item.question.question),
          since: item.question.created_at,
          action: { label: ACTION_ANSWER, kind: "open" },
        };
      }
      const worker = asker.role === "worker";
      return {
        dot: worker ? "waiting" : "accent",
        title: worker ? (asker.subtask_title ?? THE_LEADER) : THE_LEADER,
        text: askText(item.question.question),
        since: item.question.created_at,
        action: { label: ACTION_ANSWER, kind: "open" },
      };
    }
    case "summary":
      return {
        dot: "accent",
        title: SUMMARY_TITLE,
        text: item.summary === null ? null : summaryText(formatNumber(item.summary.round)),
        since: null,
        action: { label: ACTION_REVIEW, kind: "open" },
      };
  }
}

function Waited({ since }: { since: number }) {
  const now = useNow();
  return <>{formatSpan(now - since)}</>;
}

interface NeedsYouProps {
  orchestrationId: OrchestrationId;
  items: readonly NeedsYouItem[];
  /** A worker's inspector is open: one line, with the first item and its action. */
  collapsed: boolean;
  /** Opens the plan or replan of this version for review. */
  onReview?: (version: number) => void;
}

/**
 * The inbox under the title, in the design review's order. Every item is one line for now; the
 * expanded plan, question and summary bodies come with the views that review them. Nothing here
 * takes focus when an item appears.
 */
export function NeedsYou({ orchestrationId, items, collapsed, onReview }: NeedsYouProps) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const reasonId = useId();
  const [restarting, setRestarting] = useState(false);

  if (items.length === 0) {
    return null;
  }
  const shown = collapsed ? items.slice(0, 1) : items;
  const hidden = items.length - shown.length;
  // A single line (one item, or collapsed beside the inspector) does not count the wait; the list does.
  const showWaits = shown.length > 1;

  async function restart(): Promise<void> {
    setRestarting(true);
    try {
      await store.restartLeader(orchestrationId);
    } catch (raw) {
      toasts.push({ tone: "error", message: RESTART_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setRestarting(false);
    }
  }

  return (
    <section className={styles.needs} aria-label={NEEDS_LABEL}>
      {shown.map((item, index) => {
        const row = rowOf(item);
        const restarts = row.action.kind === "restart";
        const reviewable = item.kind === "plan" && onReview !== undefined;
        const enabled = restarts || reviewable;
        return (
          <div key={item.key} className={styles.row} data-needs-key={item.key} tabIndex={-1}>
            <Dot kind={row.dot} />
            <span className={styles.text}>
              <span className={styles.title}>{row.title}</span>
              {row.text === null ? null : `${item.kind === "plan" || item.kind === "summary" ? SEPARATOR : " "}${row.text}`}
            </span>
            {hidden > 0 ? <span className={styles.quiet}>{needsMore(formatNumber(hidden))}</span> : null}
            {row.since === null || !showWaits ? null : (
              <span className={cx(styles.quiet, "tabular")}>
                <Waited since={row.since} />
              </span>
            )}
            <Button
              size="sm"
              variant={index === 0 ? "primary" : "secondary"}
              data-needs-action={item.key}
              disabled={!enabled}
              pending={restarts && restarting}
              aria-describedby={enabled ? undefined : reasonId}
              title={enabled ? undefined : NOT_YET}
              onClick={() => {
                if (item.kind === "plan") {
                  onReview?.(item.version);
                } else {
                  void restart();
                }
              }}
            >
              {row.action.label}
            </Button>
          </div>
        );
      })}
      <span id={reasonId} className="visually-hidden">
        {NOT_YET}
      </span>
    </section>
  );
}
