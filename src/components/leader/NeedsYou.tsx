import { useState } from "react";

import type { ApplyId } from "../../bindings/ApplyId";
import type { NoticeView } from "../../bindings/NoticeView";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { useNow } from "../../hooks/useNow";
import type { NeedsYouItem } from "../../lib/needsYou";
import { formatList, formatNumber, formatSpan, SEPARATOR } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import * as applyText from "../apply/messages";
import { noticeContent } from "../apply/noticeContent";
import { CancelOrchestrationDialog } from "../board/CancelOrchestrationDialog";
import { CANCEL_ORCHESTRATION } from "../board/messages";
import { useToast } from "../../ui/toastContext";
import { rowOf, type ActionKind } from "./needsRow";
import styles from "./NeedsYou.module.css";
import { QuestionCard } from "./QuestionCard";
import {
  ACTION_RESTART,
  ACTION_RESUME,
  INTERRUPTED_TEXT,
  INTERRUPTED_TEXT_IDLE,
  interruptedRunning,
  interruptedRunningOne,
  LEADER_ACTIVITY,
  LEADER_INTERRUPTED,
  LEADER_STOPPED,
  LEADER_STOPPED_AFTER,
  LEADER_STOPPED_REASON_INSTALL,
  LEADER_STOPPED_REASON_LOG_IN,
  needsMore,
  NEEDS_LABEL,
  RESTART_FAILED,
} from "./messages";

function Waited({ since }: { since: number }) {
  const now = useNow();
  return <>{formatSpan(now - since)}</>;
}

/** Why the leader stopped, from its worker row: the hint when there is one, else the agent's words. */
function stoppedReason(leader: WorkerView | undefined): string | null {
  if (leader === undefined) {
    return null;
  }
  if (leader.hints.some((hint) => hint.kind === "log_in")) {
    return LEADER_STOPPED_REASON_LOG_IN;
  }
  if (leader.hints.some((hint) => hint.kind === "install_cli")) {
    return LEADER_STOPPED_REASON_INSTALL;
  }
  return leader.failure?.message ?? null;
}

interface NeedsYouProps {
  orchestrationId: OrchestrationId;
  items: readonly NeedsYouItem[];
  /** A worker's inspector is open: one line, with the first item and its action. */
  collapsed: boolean;
  /** Opens the plan or replan of this version for review. */
  onReview?: (version: number) => void;
  /** Opens the final summary for review. */
  onReviewSummary?: () => void;
  /** Leaves the collapsed form (closes the inspector) so that an item can open in place. */
  onExpand?: () => void;
  /** Opens the Activity view, for "Leader activity". */
  onActivity?: () => void;
  /** The orchestration, for Cancel orchestration beside Resume. */
  summary?: OrchestrationSummary;
  /** The leader's worker row, for the reason it stopped. */
  leader?: WorkerView | undefined;
  /** The subtasks that were running when the app closed, for "s2 and s3 were running". */
  interruptedRefs?: readonly string[];
  /** Names the worker a notice is about ("s2", "the leader"). */
  workerLabel?: (workerId: string) => string;
  /** Undo last apply, offered on the notice of conflict markers while that apply can be undone. */
  onUndo?: (applyId: ApplyId) => void;
  /** The undo is running. */
  undoing?: boolean;
}

/**
 * The inbox under the title, in the design review's order. A single question or a stopped
 * leader opens in place (running.html, states.html); several items are one line each, and
 * Answer opens that question where it is. Plans and the summary open as focused views. Nothing
 * here takes focus when an item appears.
 */
export function NeedsYou({
  orchestrationId,
  items,
  collapsed,
  onReview,
  onReviewSummary,
  onExpand,
  onActivity,
  summary,
  leader,
  interruptedRefs = [],
  workerLabel = () => applyText.A_WORKER,
  onUndo,
  undoing = false,
}: NeedsYouProps) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [restarting, setRestarting] = useState(false);
  const [chosen, setChosen] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const [dismissing, setDismissing] = useState<ReadonlySet<string>>(new Set());
  // Answers typed so far, per question, kept while the inbox collapses beside the inspector.
  const [drafts, setDrafts] = useState<ReadonlyMap<string, string>>(new Map());

  if (items.length === 0) {
    return null;
  }
  const undoable = summary?.apply.undoable_apply_id ?? null;
  const shown = collapsed ? items.slice(0, 1) : items;
  const hidden = items.length - shown.length;
  // A single line (one item, or collapsed beside the inspector) does not count the wait; the list does.
  const showWaits = shown.length > 1;
  const opens = (item: NeedsYouItem): boolean =>
    !collapsed &&
    (item.kind === "leader" ||
      (item.kind === "question" && item.question !== null) ||
      (item.kind === "notice" && item.notice !== null && noticeContent(item.notice, workerLabel(item.notice.worker_id)).detail)) &&
    (items.length === 1 || chosen === item.key);

  async function dismiss(item: NeedsYouItem): Promise<void> {
    if (item.kind !== "notice" || item.noticeId === null) {
      return;
    }
    const { noticeId } = item;
    setDismissing((held) => new Set(held).add(item.key));
    try {
      await store.dismissNotice({ orchestration_id: orchestrationId, notice_id: noticeId });
    } catch (raw) {
      toasts.push({ tone: "error", message: applyText.DISMISS_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setDismissing((held) => {
        const next = new Set(held);
        next.delete(item.key);
        return next;
      });
    }
  }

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

  function act(item: NeedsYouItem, kind: ActionKind): void {
    switch (kind) {
      case "restart":
        void restart();
        return;
      case "review":
        if (item.kind === "plan") {
          onReview?.(item.version);
        }
        return;
      case "summary":
        onReviewSummary?.();
        return;
      case "dismiss":
        void dismiss(item);
        return;
      case "open":
      case "answer":
        setChosen(item.key);
        if (collapsed) {
          onExpand?.();
        }
        return;
    }
  }

  return (
    <section className={styles.needs} aria-label={NEEDS_LABEL}>
      {shown.map((item, index) => {
        if (opens(item)) {
          return (
            <div key={item.key} data-needs-key={item.key} tabIndex={-1} className={styles.open}>
              {item.kind === "question" && item.question !== null ? (
                <QuestionCard
                  question={item.question}
                  origin={item.origin}
                  draft={drafts.get(item.key) ?? ""}
                  onDraftChange={(text) => {
                    setDrafts((held) => new Map(held).set(item.key, text));
                  }}
                />
              ) : item.kind === "notice" && item.notice !== null ? (
                <NoticeCard
                  notice={item.notice}
                  who={workerLabel(item.notice.worker_id)}
                  dismissing={dismissing.has(item.key)}
                  onDismiss={() => {
                    void dismiss(item);
                  }}
                  {...(onUndo !== undefined && undoable !== null && item.notice.kind === "conflict_markers" && (item.notice.apply_id === null || item.notice.apply_id === undoable)
                    ? {
                        onUndo: () => {
                          onUndo(undoable);
                        },
                        undoing,
                      }
                    : {})}
                />
              ) : item.kind === "leader" ? (
                <LeaderCard
                  resume={item.action === "resume"}
                  reason={stoppedReason(leader)}
                  interruptedRefs={interruptedRefs}
                  restarting={restarting}
                  onRestart={() => {
                    void restart();
                  }}
                  {...(onActivity === undefined ? {} : { onActivity })}
                  {...(summary === undefined ? {} : {
                        onCancel: () => {
                          setCancelling(true);
                        },
                      })}
                />
              ) : null}
            </div>
          );
        }
        const row = rowOf(item, workerLabel);
        const kind = row.action.kind;
        const enabled =
          kind === "restart" ||
          kind === "answer" ||
          kind === "open" ||
          (kind === "dismiss" && item.kind === "notice" && item.noticeId !== null) || (kind === "review" && onReview !== undefined) || (kind === "summary" && onReviewSummary !== undefined);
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
              pending={(kind === "restart" && restarting) || (kind === "dismiss" && dismissing.has(item.key))}
              onClick={() => {
                act(item, kind);
              }}
            >
              {row.action.label}
            </Button>
          </div>
        );
      })}
      {summary === undefined ? null : (
        <CancelOrchestrationDialog
          summary={summary}
          open={cancelling}
          onClose={() => {
            setCancelling(false);
          }}
        />
      )}
    </section>
  );
}

interface LeaderCardProps {
  resume: boolean;
  reason: string | null;
  interruptedRefs: readonly string[];
  restarting: boolean;
  onRestart: () => void;
  onActivity?: () => void;
  onCancel?: () => void;
}

/** The leader stopped, or the app closed while it worked: states.html's first two items. */
function LeaderCard({ resume, reason, interruptedRefs, restarting, onRestart, onActivity, onCancel }: LeaderCardProps) {
  const running =
    interruptedRefs.length === 0
      ? null
      : interruptedRefs.length === 1
        ? interruptedRunningOne(interruptedRefs[0] ?? "")
        : interruptedRunning(formatList(interruptedRefs));
  const text = resume
    ? interruptedRefs.length === 0
      ? INTERRUPTED_TEXT_IDLE
      : INTERRUPTED_TEXT
    : [reason, LEADER_STOPPED_AFTER].filter((part) => part !== null && part !== "").join(" ");
  return (
    <div className={styles.card}>
      <div className={styles.head}>
        <Dot kind={resume ? "warning" : "danger"} />
        <span className={styles.title}>{resume ? LEADER_INTERRUPTED : LEADER_STOPPED}</span>
        {resume && running !== null ? <span className={styles.quietInline}>{running}</span> : null}
      </div>
      <p className={styles.secondary}>{text}</p>
      <div className={styles.actions}>
        <Button variant="primary" pending={restarting} onClick={onRestart}>
          {resume ? ACTION_RESUME : ACTION_RESTART}
        </Button>
        {resume ? (
          onCancel === undefined ? null : (
            <Button variant="ghost" className={styles.danger} onClick={onCancel}>
              {CANCEL_ORCHESTRATION}
            </Button>
          )
        ) : onActivity === undefined ? null : (
          <Button variant="ghost" onClick={onActivity}>
            {LEADER_ACTIVITY}
          </Button>
        )}
      </div>
    </div>
  );
}

interface NoticeCardProps {
  notice: NoticeView;
  who: string;
  dismissing: boolean;
  onDismiss: () => void;
  onUndo?: () => void;
  undoing?: boolean;
}

/** A notice open in place (states.html): what happened, the files or changes, Dismiss and, for markers, Undo. */
function NoticeCard({ notice, who, dismissing, onDismiss, onUndo, undoing = false }: NoticeCardProps) {
  const content = noticeContent(notice, who);
  return (
    <div className={styles.card}>
      <div className={styles.head}>
        <Dot kind={content.dot} />
        <span className={styles.title}>{content.title}</span>
      </div>
      {content.text === null ? null : <p className={styles.secondary}>{content.text}</p>}
      {content.lines.length === 0 ? null : (
        <ul className={styles.lines}>
          {content.lines.map((line) => (
            <li key={line} className={cx("mono", styles.line)}>
              {line}
            </li>
          ))}
        </ul>
      )}
      {content.files.length === 0 ? null : (
        <ul className={styles.lines} aria-label={applyText.CONFLICT_FILES_LABEL}>
          {content.files.map((file) => (
            <li key={file} className={cx("mono", styles.line)}>
              {file}
            </li>
          ))}
        </ul>
      )}
      <div className={styles.actions}>
        <Button variant="primary" pending={dismissing} onClick={onDismiss}>
          {applyText.DISMISS}
        </Button>
        {onUndo === undefined ? null : (
          <Button variant="ghost" pending={undoing} onClick={onUndo}>
            {applyText.UNDO_LAST}
          </Button>
        )}
      </div>
    </div>
  );
}
