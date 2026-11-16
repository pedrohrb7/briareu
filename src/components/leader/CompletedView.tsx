import { useId, useMemo } from "react";

import type { ApplyView } from "../../bindings/ApplyView";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { DetailEntry } from "../../lib/appState";
import { formatClockShort, formatCommaList, shortSha } from "../../lib/format";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { CopyButton } from "../../ui/CopyButton";
import { Dot } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { useApplyActions } from "../apply/applyActionsContext";
import {
  appliedDetail,
  appliedHeadline,
  APPLY_TO_FOLDER,
  APPLYING_NOW,
  COPY_PATH,
  COPY_PATH_LABEL,
  OPEN_FOLDER,
  OPEN_FOLDER_LABEL,
  pendingSubtasks,
  ROLLED_BACK,
  UNDO,
  undidDetail,
  undidHeadline,
} from "../apply/messages";
import { useOpenFolder } from "../diff/useOpenFolder";
import { CleanupResult } from "./CleanupResult";
import styles from "./CompletedView.module.css";
import {
  APPLIES,
  APPLY_RUNNING,
  appliedSubline,
  applyAddsFiles,
  APPLY_ROLLED_BACK,
  COPY,
  COPY_COMMAND,
  DO_IT_YOURSELF,
  HISTORY_MERGED,
  MERGED_RECORD_NOTE,
  mergedRecordLine,
  mergedRecordLineNoBranch,
  OPEN_EVERYTHING,
  subtaskLabel,
  undoneAt,
  UNDO_RUNNING,
  WHAT_HAPPENED,
  YOUR_FOLDER,
} from "./messages";
import { resultTimeline } from "./resultTimeline";

interface CompletedViewProps {
  summary: OrchestrationSummary;
  detail: DetailEntry | undefined;
  /** "Open the graph and every event": the normal views, Activity first. */
  onOpenActivity: () => void;
}

const NO_ITEMS: never[] = [];

interface AppliesRowProps {
  apply: ApplyView;
  undoing: boolean;
  onUndo: () => void;
}

/** One apply of the list, newest first, as completed.html draws its two lines. */
function ApplyRow({ apply, undoing, onUndo }: AppliesRowProps) {
  const names = formatCommaList(apply.subtasks.map((subtask) => subtaskLabel(subtask.ref, subtask.title)));
  const time = formatClockShort(apply.applied_at ?? apply.created_at);
  if (apply.state === "rolled_back") {
    return (
      <li className={styles.applyRow}>
        <span className={cx("mono", styles.applyTime)}>{time}</span>
        <span className={styles.applyBody}>
          <span>{APPLY_ROLLED_BACK}</span>
          <span className={styles.applySub}>{`${names}. ${ROLLED_BACK}`}</span>
        </span>
      </li>
    );
  }
  const running = apply.state === "applying" || apply.state === "undoing";
  return (
    <li className={styles.applyRow}>
      <span className={cx("mono", styles.applyTime)}>{time}</span>
      <span className={styles.applyBody}>
        <span>{appliedHeadline(apply)}</span>
        <span className={styles.applySub}>{appliedSubline(names, appliedDetail(apply))}</span>
      </span>
      {running ? (
        <span className={styles.applyNote}>{apply.state === "applying" ? APPLY_RUNNING : UNDO_RUNNING}</span>
      ) : apply.undoable ? (
        <Button size="sm" pending={undoing} onClick={onUndo}>
          {UNDO}
        </Button>
      ) : apply.undone_at !== null ? (
        <span className={styles.applyNote}>{undoneAt(formatClockShort(apply.undone_at))}</span>
      ) : null}
    </li>
  );
}

/** The row of an undo, which is listed after its apply (it happened later). */
function UndoRow({ apply }: { apply: ApplyView }) {
  return (
    <li className={styles.applyRow}>
      <span className={cx("mono", styles.applyTime)}>{formatClockShort(apply.undone_at ?? apply.created_at)}</span>
      <span className={styles.applyBody}>
        <span>{undidHeadline(apply)}</span>
        <span className={styles.applySub}>{undidDetail(apply)}</span>
      </span>
    </li>
  );
}

/**
 * A completed leader orchestration (completed.html): what the approval cleaned up, what is left to
 * apply to the user's folder, the applies so far, the command to merge by hand, the record of a
 * merge made before Apply existed, and what happened, oldest first.
 */
export function CompletedView({ summary, detail, onOpenActivity }: CompletedViewProps) {
  const happenedId = useId();
  const handId = useId();
  const folderId = useId();
  const appliesId = useId();
  const historyId = useId();
  const actions = useApplyActions();
  const openFolder = useOpenFolder(summary.id);
  const summaries = detail?.summaries ?? NO_ITEMS;
  const applies = detail?.applies ?? NO_ITEMS;
  const approvedAt = summaries.find((review) => review.state === "approved")?.decided_at ?? summary.finished_at;
  const lines = useMemo(
    () =>
      resultTimeline({
        plans: detail?.plans ?? NO_ITEMS,
        questions: detail?.questions ?? NO_ITEMS,
        leaderMessages: detail?.leaderMessages ?? NO_ITEMS,
        checks: detail?.checks ?? NO_ITEMS,
        summaries,
        applies,
      }),
    [detail, summaries, applies],
  );
  const branch = summary.orchestration_branch;
  const command = branch === null ? null : `git merge ${branch}`;
  const pending = summary.apply.pending_subtasks;
  const worktree = summary.orchestration_worktree;
  const newestFirst = useMemo(() => applies.toSorted((a, b) => b.seq - a.seq), [applies]);
  const merge = summary.merge;

  return (
    <div className={styles.scroll}>
      <div className={styles.grid}>
        <div className={styles.main}>
          <CleanupResult approvedAt={approvedAt} baseRef={summary.base_ref} cleanup={summary.cleanup} />

          {pending === 0 && !summary.apply.in_flight ? null : (
            <section className={styles.section} aria-labelledby={folderId}>
              <h2 id={folderId} className={styles.heading}>
                {YOUR_FOLDER}
              </h2>
              <div className={styles.callout}>
                <Dot kind="accent" className={styles.calloutDot} />
                <div className={styles.calloutBody}>
                  <p className={styles.calloutTitle}>{summary.apply.in_flight ? APPLYING_NOW : pendingSubtasks(pending)}</p>
                  <p className={styles.quiet}>{applyAddsFiles(summary.repo_path)}</p>
                </div>
              </div>
              <div className={styles.actions}>
                {pending === 0 ? null : (
                  <Button
                    variant="primary"
                    disabled={summary.apply.in_flight || summary.repo_missing}
                    onClick={() => {
                      actions.openApply();
                    }}
                  >
                    {APPLY_TO_FOLDER}
                  </Button>
                )}
                {worktree === null ? null : (
                  <>
                    <Button
                      variant="ghost"
                      aria-label={OPEN_FOLDER_LABEL}
                      onClick={() => {
                        openFolder({ kind: "orchestration" });
                      }}
                    >
                      {OPEN_FOLDER}
                    </Button>
                    <CopyButton variant="button" value={worktree} label={COPY_PATH_LABEL} text={COPY_PATH} />
                  </>
                )}
              </div>
            </section>
          )}

          {applies.length === 0 ? null : (
            <section className={styles.section} aria-labelledby={appliesId}>
              <h2 id={appliesId} className="label">
                {APPLIES}
              </h2>
              <ul>
                {newestFirst.flatMap((apply) => {
                  const rows = [
                    <ApplyRow
                      key={apply.id}
                      apply={apply}
                      undoing={actions.undoing === apply.id}
                      onUndo={() => {
                        actions.undo(apply.id);
                      }}
                    />,
                  ];
                  if (apply.state === "undone") {
                    rows.unshift(<UndoRow key={`undo-${apply.id}`} apply={apply} />);
                  }
                  return rows;
                })}
              </ul>
            </section>
          )}

          {command === null || merge !== null ? null : (
            <section className={styles.section} aria-labelledby={handId}>
              <h2 id={handId} className="label">
                {DO_IT_YOURSELF}
              </h2>
              <div className={styles.cmd}>
                <span className={styles.cmdText} title={command}>
                  {command}
                </span>
                <CopyButton value={command} label={COPY_COMMAND} variant="text" text={COPY} />
              </div>
            </section>
          )}

          {merge === null ? null : (
            <section className={styles.section} aria-labelledby={historyId}>
              <h2 id={historyId} className="label">
                {HISTORY_MERGED}
              </h2>
              <div className={styles.panel}>
                <p className={styles.mergedLine}>
                  <Dot kind="success" />
                  <span>
                    {summary.base_ref === null
                      ? mergedRecordLineNoBranch(formatClockShort(merge.at), shortSha(merge.commit))
                      : mergedRecordLine(summary.base_ref, formatClockShort(merge.at), shortSha(merge.commit))}
                  </span>
                </p>
                <p className={styles.quiet}>{MERGED_RECORD_NOTE}</p>
              </div>
            </section>
          )}
        </div>

        <section className={styles.side} aria-labelledby={happenedId}>
          <h2 id={happenedId} className={cx("label", styles.sideLabel)}>
            {WHAT_HAPPENED}
          </h2>
          <ol>
            {lines.map((line) => (
              <li key={line.key} className={styles.line}>
                <span className={cx(styles.time, "tabular")}>{formatClockShort(line.at)}</span>
                <span className={styles.prose}>{line.text}</span>
              </li>
            ))}
          </ol>
          <LinkButton className={styles.everything} onClick={onOpenActivity}>
            {OPEN_EVERYTHING}
          </LinkButton>
        </section>
      </div>
    </div>
  );
}
