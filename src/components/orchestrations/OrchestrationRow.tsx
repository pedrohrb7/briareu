import { memo } from "react";

import type { OrchestrationId } from "../../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { formatNumber, formatTotalCost, workerCountParts } from "../../lib/format";
import { Badge } from "../../ui/Badge";
import { AlertIcon } from "../../ui/icons";
import { OrchestrationStateBadge } from "./OrchestrationStateBadge";
import { cx } from "../../ui/cx";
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

/** One orchestration in the sidebar: goal, state, worker counts, total cost (rule 13 markers). */
export const OrchestrationRow = memo(function OrchestrationRow({
  summary,
  selected,
  onSelect,
}: OrchestrationRowProps) {
  const counts = workerCountParts(summary.worker_counts);
  return (
    <button
      type="button"
      className={styles.row}
      aria-current={selected ? "true" : undefined}
      onClick={() => {
        onSelect(summary.id);
      }}
    >
      <span className={styles.goal} title={summary.goal}>
        {summary.goal}
      </span>
      <span className={styles.status}>
        <OrchestrationStateBadge state={summary.state} />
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
      <span className={styles.meta}>
        <span className={cx(styles.cost, "tabular")}>{`Cost ${formatTotalCost(summary.totals)}`}</span>
        {summary.repo_missing ? (
          <Badge tone="danger" icon={<AlertIcon />}>
            Repository missing
          </Badge>
        ) : null}
      </span>
    </button>
  );
});
