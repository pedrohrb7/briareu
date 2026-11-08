import { memo } from "react";

import type { OrchestrationId } from "../../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { hasProblems } from "../../lib/orchestrationState";
import { formatNumber, formatTotalCost, workerCountParts } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { NoteText } from "../../ui/StateText";
import { OrchestrationStateText } from "./OrchestrationStateText";
import styles from "./OrchestrationRow.module.css";

/** One whole string per state; the number is formatted by `formatNumber`. */
const COUNT_TEXT = {
  running: (n: string) => `${n} running`,
  waiting: (n: string) => `${n} waiting`,
  starting: (n: string) => `${n} starting`,
  queued: (n: string) => `${n} queued`,
  succeeded: (n: string) => `${n} succeeded`,
  failed: (n: string) => `${n} failed`,
  cancelled: (n: string) => `${n} cancelled`,
  interrupted: (n: string) => `${n} interrupted`,
} as const;

interface OrchestrationRowProps {
  summary: OrchestrationSummary;
  selected: boolean;
  onSelect: (id: OrchestrationId) => void;
}

/** One orchestration in the sidebar: dot and goal, the total cost, then state words and worker counts. */
export const OrchestrationRow = memo(function OrchestrationRow({ summary, selected, onSelect }: OrchestrationRowProps) {
  const counts = workerCountParts(summary.worker_counts);
  const running = summary.state === "running";
  return (
    <button
      type="button"
      className={styles.row}
      aria-current={selected ? "true" : undefined}
      onClick={() => {
        onSelect(summary.id);
      }}
    >
      <span className={styles.top}>
        <Dot kind={running ? "running" : hasProblems(summary) ? "warning" : "success"} />
        <span className={styles.goal} title={summary.goal}>
          {summary.goal}
        </span>
        <span className={cx(styles.cost, "tabular")}>
          <span className="visually-hidden">Cost </span>
          {formatTotalCost(summary.totals)}
        </span>
      </span>
      <span className={styles.status}>
        <OrchestrationStateText summary={summary} className={styles.state} />
        <span className={cx(styles.counts, "tabular")}>
          {counts.length === 0
            ? "No workers"
            : counts.map((part, index) => (
                <span key={part.state}>
                  {index > 0 ? ", " : ""}
                  <span className={part.state === "failed" ? styles.failed : undefined}>
                    {COUNT_TEXT[part.state](formatNumber(part.count))}
                  </span>
                </span>
              ))}
        </span>
      </span>
      {summary.repo_missing ? <NoteText tone="danger">Repository missing</NoteText> : null}
    </button>
  );
});
