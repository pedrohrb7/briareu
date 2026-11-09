import { useEffect, useId, useMemo, useState } from "react";

import type { FieldError as FieldErrorRow } from "../../bindings/FieldError";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { PlanVersionView } from "../../bindings/PlanVersionView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { useNow } from "../../hooks/useNow";
import { formatNumber, formatRelative } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { currentPlanOf, planApprovalErrors, validatePlan } from "../../lib/validation";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { FieldError } from "../../ui/Field";
import { Notice } from "../../ui/Notice";
import { LinkButton } from "../../ui/LinkButton";
import { Spinner } from "../../ui/Spinner";
import { useToast } from "../../ui/toastContext";
import { CancelOrchestrationDialog } from "../board/CancelOrchestrationDialog";
import { CANCEL_ORCHESTRATION } from "../board/messages";
import { diffAgainst, errorsByRow, toPlanInput } from "./draft";
import { FeedbackDialog } from "./FeedbackDialog";
import {
  APPROVE_CHANGE,
  APPROVE_CHANGE_FAILED,
  APPROVE_PLAN,
  APPROVE_PLAN_FAILED,
  BRIEFS_FAILED,
  BRIEFS_RETRY,
  diffCounts,
  editsText,
  FEEDBACK_FAILED,
  feedbackBy,
  LEADER_PAUSED,
  LEAVE_REVIEW,
  LOADING_BRIEFS,
  newerWithEdits,
  NEEDS_A_SUBTASK,
  NOTICE_DISMISS,
  PLAN_HEADING,
  planMeta,
  problemsText,
  REPLAN_HEADING,
  REPLAN_KEEPS_RUNNING,
  replanMeta,
  SEND_FEEDBACK,
} from "./messages";
import { PlanTable } from "./PlanTable";
import styles from "./PlanReview.module.css";
import type { PlanDraft } from "./usePlanDraft";

interface PlanReviewProps {
  summary: OrchestrationSummary;
  /** The pending version under review. */
  plan: PlanVersionView;
  /** The user's edits, kept by the page so that stepping away does not lose them. */
  draft: PlanDraft;
  /** Back to the normal view without deciding. */
  onLeave: () => void;
}

const NO_ITEMS: never[] = [];

/** "version 1 \u00b7 2 min ago"; the age keeps counting. */
function PlanMeta({ version, at }: { version: number; at: number }) {
  const now = useNow();
  return <>{planMeta(formatNumber(version), formatRelative(at, now))}</>;
}

/** What the user told the leader, and when: "You, 4 min ago: keep the export button out of the toolbar." */
function FeedbackLine({ text, at }: { text: string; at: number }) {
  const now = useNow();
  return (
    <p className={styles.rationale}>
      <span className={styles.quiet}>{feedbackBy(formatRelative(at, now))}</span> {text}
    </p>
  );
}

/**
 * The plan to approve (plan.html) or the change to approve (replan.html), told by whether the
 * version is based on an approved one. Both can be edited; the accepted subtasks of a replan cannot.
 */
export function PlanReview({ summary, plan, draft, onLeave }: PlanReviewProps) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const headingId = useId();
  const statusId = useId();
  const detail = useAppStore((state) => state.details.get(summary.id));
  const limits = useAppStore((state) => state.appInfo?.limits);
  const plans = detail?.plans ?? NO_ITEMS;
  const subtasks = detail?.subtasks ?? NO_ITEMS;
  const replan = plan.based_on !== null;
  const mode = replan ? "replan" : "plan";
  const basis = replan ? plans.find((candidate) => candidate.version === plan.based_on) : undefined;

  const [cancelling, setCancelling] = useState(false);
  const [approving, setApproving] = useState(false);
  const [refused, setRefused] = useState<{ rows: unknown; errors: FieldErrorRow[] } | null>(null);
  const [asking, setAsking] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [sending, setSending] = useState(false);
  const [feedbackError, setFeedbackError] = useState<string | null>(null);

  // --- Whole briefs: the lists cut them, and a cut brief must never be sent back as an edit. ---
  const locked = plan.subtasks.some((subtask) => subtask.brief_truncated);
  const wanted = [
    ...(locked ? [plan.version] : []),
    ...(replan && plan.based_on !== null && (basis === undefined || basis.subtasks.some((subtask) => subtask.brief_truncated)) ? [plan.based_on] : []),
  ].join(",");
  const [loadFailed, setLoadFailed] = useState(0);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (wanted === "") {
      return;
    }
    for (const version of wanted.split(",").map(Number)) {
      store.getPlanVersion(summary.id, version).catch(() => {
        setLoadFailed(attempt + 1);
      });
    }
  }, [store, summary.id, wanted, attempt]);
  const briefsFailed = locked && loadFailed > attempt;

  // --- What the table shows ---
  const rows = draft.rows;
  const subtaskByRef = useMemo(() => new Map(subtasks.map((subtask) => [subtask.ref, subtask])), [subtasks]);
  const basisByRef = useMemo(() => new Map((basis?.subtasks ?? NO_ITEMS).map((subtask) => [subtask.ref, subtask])), [basis]);
  const edited = draft.edits > 0;
  const diff = useMemo(
    () => (edited && basis !== undefined ? diffAgainst(basis.subtasks, rows) : plan.diff),
    [edited, basis, rows, plan.diff],
  );

  // --- Validation: instant for what the user edited; the leader's own plan was checked by the core. ---
  const problems = useMemo(() => {
    if (!edited) {
      return [];
    }
    const input = toPlanInput(rows);
    const current = replan ? currentPlanOf(plans, subtasks) : null;
    const knownRefs = [...(current?.subtasks.map((subtask) => subtask.ref) ?? []), ...plan.subtasks.map((subtask) => subtask.ref)];
    return [
      ...validatePlan(input, { ...(limits === undefined ? {} : { limits }), providers: null, current, knownRefs }),
      ...planApprovalErrors(input),
    ];
  }, [edited, rows, replan, plans, subtasks, plan.subtasks, limits]);
  const fromCore = refused?.rows === rows ? refused.errors : NO_ITEMS;
  const allProblems = [...problems, ...fromCore.filter((core) => !problems.some((own) => own.field === core.field && own.message === core.message))];
  const errors = errorsByRow(allProblems, rows.length);

  const blocked = rows.length === 0 ? NEEDS_A_SUBTASK : allProblems.length > 0 ? problemsText(allProblems.length) : null;
  const status = blocked ?? (edited ? editsText(draft.edits, formatNumber(plan.version + 1)) : replan ? REPLAN_KEEPS_RUNNING : null);

  async function approve(): Promise<void> {
    setApproving(true);
    try {
      await store.approvePlan({
        orchestration_id: summary.id,
        version: plan.version,
        ...(edited ? { edited: toPlanInput(rows) } : {}),
      });
      draft.settle();
    } catch (raw) {
      const { error } = toApiCallError(raw);
      if (edited && error.code === "invalid_input" && error.fields.length > 0) {
        setRefused({ rows, errors: error.fields });
      } else {
        toasts.push({ tone: "error", message: replan ? APPROVE_CHANGE_FAILED : APPROVE_PLAN_FAILED, detail: error.message });
      }
    } finally {
      setApproving(false);
    }
  }

  async function sendFeedback(text: string): Promise<void> {
    setSending(true);
    setFeedbackError(null);
    try {
      await store.rejectPlan({ orchestration_id: summary.id, version: plan.version, feedback: text });
      draft.settle();
      setAsking(false);
      setFeedback("");
    } catch (raw) {
      setFeedbackError(`${FEEDBACK_FAILED} ${toApiCallError(raw).error.message}`);
    } finally {
      setSending(false);
    }
  }

  // The feedback the user gave that led to this version.
  const previous = plans
    .filter((candidate) => candidate.status === "rejected" && candidate.feedback !== null && candidate.version < plan.version && candidate.version > (plan.based_on ?? 0))
    .at(-1);

  const counts = diff === null ? [] : diffCounts(diff);
  const dormant = summary.leader?.state === "dormant";

  return (
    <section className={styles.view} aria-labelledby={headingId}>
      <div className={styles.scroll}>
        <div className={styles.column}>
          {draft.newer === null ? null : (
            <Notice tone="info" role="status">
              <div className={styles.newer}>
                <p>
                  {newerWithEdits(formatNumber(draft.newer.from), formatNumber(draft.newer.to))}
                </p>
                <LinkButton onClick={draft.dismissNewer}>{NOTICE_DISMISS}</LinkButton>
              </div>
            </Notice>
          )}

          <div className={cx(styles.intro, replan && styles.replanIntro)}>
            <div className={styles.titleRow}>
              <h2 id={headingId} className={styles.heading}>
                {replan ? REPLAN_HEADING : PLAN_HEADING}
              </h2>
              <span className={styles.meta}>
                {replan ? replanMeta(formatNumber(plan.version), counts) : <PlanMeta version={plan.version} at={plan.created_at} />}
              </span>
              <Button variant="ghost" size="sm" className={styles.leave} onClick={onLeave}>
                {LEAVE_REVIEW}
              </Button>
            </div>
            {previous?.feedback == null ? null : <FeedbackLine text={previous.feedback} at={previous.decided_at ?? previous.created_at} />}
            {plan.rationale === "" ? null : <p className={styles.rationale}>{plan.rationale}</p>}
            {dormant ? (
              <p className={styles.paused}>
                <Dot kind="dormant" />
                <span>{LEADER_PAUSED}</span>
              </p>
            ) : null}
          </div>

          {locked ? (
            briefsFailed ? (
              <Notice tone="danger" role="alert">
                <div className={styles.newer}>
                  <p>{BRIEFS_FAILED}</p>
                  <LinkButton
                    onClick={() => {
                      setAttempt(loadFailed);
                    }}
                  >
                    {BRIEFS_RETRY}
                  </LinkButton>
                </div>
              </Notice>
            ) : (
              <p className={styles.loading} role="status">
                <Spinner /> {LOADING_BRIEFS}
              </p>
            )
          ) : null}

          <PlanTable
            ctx={{ mode, rows, diff, subtasks: subtaskByRef, basis: basisByRef }}
            draft={draft}
            errors={errors}
            locked={locked}
          />
          {errors.plan.length === 0 ? null : (
            <div className={styles.problems}>
              {errors.plan.map((message) => (
                <FieldError key={message}>{message}</FieldError>
              ))}
            </div>
          )}
        </div>
      </div>

      <footer className={styles.footer}>
        {replan ? null : (
          <Button
            variant="ghost"
            className={styles.cancel}
            onClick={() => {
              setCancelling(true);
            }}
          >
            {CANCEL_ORCHESTRATION}
          </Button>
        )}
        <p id={statusId} className={cx(styles.status, replan && styles.statusStart)}>
          {status}
        </p>
        <Button
          onClick={() => {
            setAsking(true);
          }}
        >
          {SEND_FEEDBACK}
        </Button>
        <Button
          variant="primary"
          pending={approving}
          disabled={blocked !== null}
          aria-describedby={blocked === null ? undefined : statusId}
          onClick={() => {
            void approve();
          }}
        >
          {replan ? APPROVE_CHANGE : APPROVE_PLAN}
        </Button>
      </footer>

      <CancelOrchestrationDialog
        summary={summary}
        open={cancelling}
        onClose={() => {
          setCancelling(false);
        }}
      />
      <FeedbackDialog
        open={asking}
        text={feedback}
        onTextChange={setFeedback}
        {...(limits === undefined ? {} : { limit: limits.feedback_max })}
        pending={sending}
        error={feedbackError}
        onSend={(text) => {
          void sendFeedback(text);
        }}
        onClose={() => {
          setAsking(false);
          setFeedbackError(null);
        }}
      />
    </section>
  );
}
