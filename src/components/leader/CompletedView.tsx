import { useId, useMemo } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { DetailEntry } from "../../lib/appState";
import { formatClockShort } from "../../lib/format";
import { cx } from "../../ui/cx";
import { CopyButton } from "../../ui/CopyButton";
import { LinkButton } from "../../ui/LinkButton";
import { CleanupResult } from "./CleanupResult";
import styles from "./CompletedView.module.css";
import { MergeAction } from "./MergeAction";
import { COPY, COPY_COMMAND, DO_IT_YOURSELF, OPEN_EVERYTHING, WHAT_HAPPENED } from "./messages";
import { resultTimeline } from "./resultTimeline";

interface CompletedViewProps {
  summary: OrchestrationSummary;
  detail: DetailEntry | undefined;
  /** "Open the graph and every event": the normal views, Activity first. */
  onOpenActivity: () => void;
}

const NO_ITEMS: never[] = [];

/**
 * A completed leader orchestration (completed.html): what the approval cleaned up, the merge into
 * the user's branch, the command to do it by hand, and what happened, oldest first.
 */
export function CompletedView({ summary, detail, onOpenActivity }: CompletedViewProps) {
  const happenedId = useId();
  const handId = useId();
  const summaries = detail?.summaries ?? NO_ITEMS;
  const approvedAt = summaries.find((review) => review.state === "approved")?.decided_at ?? summary.finished_at;
  const lines = useMemo(
    () =>
      resultTimeline({
        plans: detail?.plans ?? NO_ITEMS,
        questions: detail?.questions ?? NO_ITEMS,
        leaderMessages: detail?.leaderMessages ?? NO_ITEMS,
        checks: detail?.checks ?? NO_ITEMS,
        summaries,
        merge: summary.merge,
        baseRef: summary.base_ref,
      }),
    [detail, summaries, summary.merge, summary.base_ref],
  );
  const branch = summary.orchestration_branch;
  const command = branch === null ? null : `git merge ${branch}`;

  return (
    <div className={styles.scroll}>
      <div className={styles.grid}>
        <div className={styles.main}>
          <CleanupResult approvedAt={approvedAt} cleanup={summary.cleanup} />
          <MergeAction summary={summary} />
          {command === null || summary.merge !== null ? null : (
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
