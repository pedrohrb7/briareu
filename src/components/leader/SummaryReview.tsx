import { useId, useMemo, useState } from "react";

import type { BranchFile } from "../../bindings/BranchFile";
import type { ChangedFile } from "../../bindings/ChangedFile";
import type { ChangeSource } from "../../bindings/ChangeSource";
import type { CheckCommandView } from "../../bindings/CheckCommandView";
import type { CheckView } from "../../bindings/CheckView";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { ReviewSummaryView } from "../../bindings/ReviewSummaryView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { formatCheckDuration, formatNumber, formatPlural } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot, type DotKind } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { Notice, type NoticeTone } from "../../ui/Notice";
import { useToast } from "../../ui/toastContext";
import { useApplyActions } from "../apply/applyActionsContext";
import { APPLY_TO_FOLDER } from "../apply/messages";
import { ChangesDialog } from "../diff/ChangesDialog";
import { visibleText } from "../diff/diffModel";
import { Path } from "../diff/DiffFileList";
import { FeedbackDialog, type FeedbackCopy } from "../plan/FeedbackDialog";
import { CheckOutputDialog } from "./CheckOutputDialog";
import {
  APPROVE_RESULT,
  APPROVE_RESULT_FAILED,
  BACK_TO_BOARD,
  BRANCH_CHANGES_TITLE,
  CHANGES_EMPTY,
  CHANGES_FAILED,
  CHANGES_HINT,
  CHANGES_LABEL,
  CHANGES_PLACEHOLDER,
  CHANGES_SEND,
  CHANGES_TITLE,
  changesTooLong,
  CHECK_OUTPUT,
  CHECK_TIMED_OUT,
  checkExit,
  checkOutputTitle,
  checkRunning,
  FILE_STATUS_LETTER,
  FILE_STATUS_WORDS,
  nothingCommittedApply,
  renamedFrom,
  REQUEST_CHANGES,
  subtaskChangesTitle,
  SUMMARY_CHANGED,
  SUMMARY_CHECKS,
  SUMMARY_DID,
  SUMMARY_FOOTER,
  SUMMARY_FOOTER_PENDING,
  SUMMARY_HEADING,
  SUMMARY_ISSUES,
  SUMMARY_NO_CHANGES,
  SUMMARY_NO_CHECKS,
  summaryRound,
  VERDICT_NONE,
  VERDICT_WORDS,
  VIEW_CHANGES,
  viewChangesLabel,
} from "./messages";
import styles from "./SummaryReview.module.css";

const CHANGES_COPY: FeedbackCopy = {
  title: CHANGES_TITLE,
  label: CHANGES_LABEL,
  placeholder: CHANGES_PLACEHOLDER,
  hint: CHANGES_HINT,
  empty: CHANGES_EMPTY,
  tooLong: changesTooLong,
  send: CHANGES_SEND,
};

const VERDICT_TONE: Record<NonNullable<ReviewSummaryView["body"]["verdict"]>, NoticeTone> = {
  ready: "success",
  ready_with_issues: "warning",
  not_ready: "danger",
};

interface SummaryReviewProps {
  summary: OrchestrationSummary;
  review: ReviewSummaryView;
  /** Every check of the orchestration; the summary names the ones that back it. */
  checks: readonly CheckView[];
  /** Back to the board without deciding. */
  onLeave: () => void;
}

/** Ended well, failed, or still running: the dot of one command row. */
function commandDot(command: CheckCommandView): DotKind {
  return command.exit_code === 0 && !command.timed_out ? "success" : "danger";
}

/** What the changes dialog is open on: a subtask's accepted attempt, or the whole branch. */
interface Viewing {
  title: string;
  source: ChangeSource;
  files: readonly (ChangedFile | BranchFile)[];
  initialPath: string | null;
}

/** "+86 -4", "+2", or nothing for a binary file or a summary stored without counts. */
function lineCounts(file: BranchFile): string | null {
  if (file.added === null || file.removed === null) {
    return null;
  }
  const parts = [`+${formatNumber(file.added)}`];
  if (file.removed > 0) {
    parts.push(`-${formatNumber(file.removed)}`);
  }
  return parts.join(" ");
}

/**
 * The leader's final summary as summary.html draws it: the verdict and recommendation, what each
 * subtask did, known issues, the checks with their output, the files changed on the branch, and
 * the footer with Request changes and Approve result.
 */
export function SummaryReview({ summary, review, checks, onLeave }: SummaryReviewProps) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const headingId = useId();
  const limit = useAppStore((state) => state.appInfo?.limits.feedback_max);
  const leaderId = summary.leader?.worker_id;
  const applyActions = useApplyActions();
  const subtasks = useAppStore((state) => state.details.get(summary.id)?.subtasks);
  const [viewing, setViewing] = useState<Viewing | null>(null);
  const [approving, setApproving] = useState(false);
  const [asking, setAsking] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [sending, setSending] = useState(false);
  const [feedbackError, setFeedbackError] = useState<string | null>(null);
  const [output, setOutput] = useState<CheckCommandView | null>(null);

  const body = review.body;
  const backing = body.checks.map((ref) => checks.find((check) => check.ref === ref)).filter((check) => check !== undefined);
  const verdict = body.verdict;
  const pending = summary.apply.pending_subtasks;
  const applyBlocked = summary.apply.in_flight || summary.repo_missing;
  // The attempt each subtask had accepted, by ref: "View changes" reads that worker's result.
  const acceptedBy = useMemo(() => {
    const byRef = new Map<string, string>();
    for (const item of subtasks ?? []) {
      if (item.accepted !== null) {
        byRef.set(item.ref, item.accepted.worker_id);
      }
    }
    return byRef;
  }, [subtasks]);

  function viewSubtask(ref: string, title: string, workerId: string): void {
    const files = store.getState().workers.get(workerId)?.changed_files ?? [];
    setViewing({ title: subtaskChangesTitle(visibleText(ref), visibleText(title)), source: { kind: "worker", worker_id: workerId }, files, initialPath: null });
  }

  function viewBranchFile(path: string): void {
    setViewing({ title: BRANCH_CHANGES_TITLE, source: { kind: "branch", summary_id: review.id }, files: review.changed_files, initialPath: path });
  }

  async function approve(): Promise<void> {
    setApproving(true);
    try {
      await store.approveResult({ orchestration_id: summary.id, summary_id: review.id });
    } catch (raw) {
      toasts.push({ tone: "error", message: APPROVE_RESULT_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setApproving(false);
    }
  }

  async function requestChanges(text: string): Promise<void> {
    setSending(true);
    setFeedbackError(null);
    try {
      await store.requestChanges({ orchestration_id: summary.id, summary_id: review.id, feedback: text });
      setAsking(false);
      setFeedback("");
    } catch (raw) {
      setFeedbackError(`${CHANGES_FAILED} ${toApiCallError(raw).error.message}`);
    } finally {
      setSending(false);
    }
  }

  return (
    <section className={styles.view} aria-labelledby={headingId}>
      <div className={styles.scroll}>
        <div className={styles.grid}>
          <div className={styles.main}>
            <div className={styles.intro}>
              <div className={styles.titleRow}>
                <h2 id={headingId} className={styles.heading}>
                  {SUMMARY_HEADING}
                </h2>
                <span className={styles.meta}>{summaryRound(formatNumber(review.round))}</span>
                <Button variant="ghost" size="sm" className={styles.leave} onClick={onLeave}>
                  {BACK_TO_BOARD}
                </Button>
              </div>
              <Notice tone={verdict === null ? "info" : VERDICT_TONE[verdict]} title={verdict === null ? VERDICT_NONE : VERDICT_WORDS[verdict]}>
                {body.recommendation.trim() === "" ? null : <p className={styles.prose}>{body.recommendation}</p>}
              </Notice>
            </div>

            {body.subtasks.length === 0 ? null : (
              <section className={styles.block}>
                <h3 className={cx("label", styles.label)}>{SUMMARY_DID}</h3>
                <ul>
                  {body.subtasks.map((item) => {
                    const workerId = acceptedBy.get(item.ref);
                    return (
                      <li key={item.ref} className={styles.did}>
                        <span className={cx("mono", styles.ref)}>{item.ref}</span>
                        <span className={styles.didTitle}>{item.title}</span>
                        <span className={styles.prose}>{item.summary}</span>
                        {workerId === undefined ? null : (
                          <LinkButton
                            className={styles.viewChanges}
                            aria-label={viewChangesLabel(item.ref, item.title)}
                            onClick={() => {
                              viewSubtask(item.ref, item.title, workerId);
                            }}
                          >
                            {VIEW_CHANGES}
                          </LinkButton>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </section>
            )}

            {body.known_issues.trim() === "" ? null : (
              <section className={styles.issues}>
                <h3 className="label">{SUMMARY_ISSUES}</h3>
                <p className={styles.prose}>{body.known_issues}</p>
              </section>
            )}
          </div>

          <div className={styles.side}>
            <section className={styles.checks}>
              <h3 className={cx("label", styles.sideLabel)}>{SUMMARY_CHECKS}</h3>
              {backing.length === 0 ? <p className={styles.quiet}>{SUMMARY_NO_CHECKS}</p> : null}
              <ul>
                {backing.flatMap((check) =>
                  check.state === "running"
                    ? check.commands.map((command) => (
                        <li key={`${check.ref}:${command}`} className={styles.check}>
                          <Dot kind="running" />
                          <span className={cx("mono", styles.command)}>{command}</span>
                          <span className={styles.duration}>{checkRunning}</span>
                        </li>
                      ))
                    : check.results.map((result, index) => (
                        <li key={`${check.ref}:${String(index)}`} className={styles.check}>
                          <Dot kind={commandDot(result)} />
                          <span className={cx("mono", styles.command)} title={result.command}>
                            {result.command}
                          </span>
                          {result.exit_code === 0 && !result.timed_out ? null : (
                            <span className={styles.failed}>
                              {result.timed_out ? CHECK_TIMED_OUT : checkExit(result.exit_code === null ? "-" : formatNumber(result.exit_code))}
                            </span>
                          )}
                          <span className={cx(styles.duration, "tabular")}>{formatCheckDuration(result.duration_ms)}</span>
                          <LinkButton
                            aria-label={checkOutputTitle(result.command)}
                            onClick={() => {
                              setOutput(result);
                            }}
                          >
                            {CHECK_OUTPUT}
                          </LinkButton>
                        </li>
                      )),
                )}
              </ul>
            </section>

            <section>
              <h3 className={cx("label", styles.sideLabel, "tabular")}>{formatPlural(review.changed_files.length, SUMMARY_CHANGED)}</h3>
              {review.changed_files.length === 0 ? <p className={styles.quiet}>{SUMMARY_NO_CHANGES}</p> : null}
              <ul>
                {review.changed_files.map((file) => {
                  const renamed = file.status === "renamed" && file.old_path !== undefined;
                  return (
                    <li key={file.path}>
                      <button
                        type="button"
                        className={cx(styles.file, renamed && styles.renamedRow)}
                        onClick={() => {
                          viewBranchFile(file.path);
                        }}
                      >
                        <span className={cx(styles.letter, styles[file.status])} aria-hidden="true">
                          {FILE_STATUS_LETTER[file.status]}
                        </span>
                        <span className="visually-hidden">
                          {renamed ? renamedFrom(visibleText(file.old_path ?? ""), visibleText(file.path)) : FILE_STATUS_WORDS[file.status]}
                        </span>
                        {" "}
                        {renamed ? (
                          <span className={styles.paths} aria-hidden="true">
                            <Path path={file.old_path ?? ""} quiet className={styles.pathFill} />
                            <Path path={file.path} className={styles.pathFill} />
                          </span>
                        ) : (
                          <Path path={file.path} className={styles.pathFill} />
                        )}
                        {lineCounts(file) === null ? null : (
                          <>
                            {" "}
                            <span className={styles.counts}>{lineCounts(file)}</span>
                          </>
                        )}
                      </button>
                    </li>
                  );
                })}
              </ul>
            </section>
          </div>
        </div>
      </div>

      <footer className={styles.footer}>
        <div className={styles.status}>
          {pending > 0 ? <p className={styles.statusMain}>{nothingCommittedApply(pending)}</p> : null}
          <p>{pending > 0 ? SUMMARY_FOOTER_PENDING : SUMMARY_FOOTER}</p>
        </div>
        <Button
          onClick={() => {
            setAsking(true);
          }}
        >
          {REQUEST_CHANGES}
        </Button>
        <Button
          variant={pending > 0 ? "secondary" : "primary"}
          pending={approving}
          onClick={() => {
            void approve();
          }}
        >
          {APPROVE_RESULT}
        </Button>
        {pending > 0 ? (
          <Button
            variant="primary"
            disabled={applyBlocked}
            onClick={() => {
              applyActions.openApply();
            }}
          >
            {APPLY_TO_FOLDER}
          </Button>
        ) : null}
      </footer>

      <FeedbackDialog
        open={asking}
        copy={CHANGES_COPY}
        text={feedback}
        onTextChange={setFeedback}
        {...(limit === undefined ? {} : { limit })}
        pending={sending}
        error={feedbackError}
        onSend={(text) => {
          void requestChanges(text);
        }}
        onClose={() => {
          setAsking(false);
          setFeedbackError(null);
        }}
      />
      {viewing === null ? null : (
        <ChangesDialog
          open
          title={viewing.title}
          onClose={() => {
            setViewing(null);
          }}
          orchestrationId={summary.id}
          source={viewing.source}
          files={viewing.files}
          initialPath={viewing.initialPath}
        />
      )}
      <CheckOutputDialog
        command={output}
        leaderId={leaderId}
        onClose={() => {
          setOutput(null);
        }}
      />
    </section>
  );
}
