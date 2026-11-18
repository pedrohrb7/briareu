import { memo } from "react";

import type { OrchestrationId } from "../../bindings/OrchestrationId";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { formatNumber, formatPlural } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { configSentence, ROW_NEEDS, ROW_NOT_MERGED, ROW_REPO_MISSING, rowState } from "./messages";
import styles from "./OrchestrationRow.module.css";
import { orchestrationStatus } from "./status";

interface OrchestrationRowProps {
  summary: OrchestrationSummary;
  selected: boolean;
  onSelect: (id: OrchestrationId) => void;
}

/**
 * One orchestration in the sidebar, one line as the prototype draws it: a dot, the goal and, in
 * leader mode, how many items wait for the user, or "not merged" once completed (completed.html). The state
 * is also said in words for assistive technology.
 */
export const OrchestrationRow = memo(function OrchestrationRow({ summary, selected, onSelect }: OrchestrationRowProps) {
  const status = orchestrationStatus(summary);
  const config = configSentence(summary.config);
  return (
    <button
      type="button"
      className={styles.row}
      aria-current={selected ? "true" : undefined}
      onClick={() => {
        onSelect(summary.id);
      }}
    >
      <Dot kind={status.sideDot} />
      <span className={styles.goal} title={summary.goal}>
        {summary.goal}
      </span>
      {" "}
      <span className="visually-hidden">{rowState(status.listWords)}</span>
      {status.needs > 0 ? (
        <>
          {" "}
          <span className="visually-hidden">{formatPlural(status.needs, ROW_NEEDS)}</span>
          <span className={cx(styles.count, "tabular")} aria-hidden="true">
            {formatNumber(status.needs)}
          </span>
        </>
      ) : status.notMerged ? (
        <>
          {" "}
          <span className={styles.count}>{ROW_NOT_MERGED}</span>
        </>
      ) : null}
      {config === null ? null : (
        <>
          {" "}
          <span className="visually-hidden">{config}</span>
        </>
      )}
      {summary.repo_missing ? (
        <>
          {" "}
          <span className="visually-hidden">{ROW_REPO_MISSING}</span>
        </>
      ) : null}
    </button>
  );
});
