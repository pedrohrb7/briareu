import type { WorkerView } from "../../bindings/WorkerView";
import { useNow } from "../../hooks/useNow";
import { isTicking, neverStarted } from "../../lib/board";
import { formatCardTokens, formatElapsed, formatWorkerCost } from "../../lib/format";
import { cx } from "../../ui/cx";
import { CANCELLED_BEFORE_START, NO_USAGE, WAITING_FOR_SLOT } from "./messages";
import styles from "./WorkerNumbers.module.css";

/**
 * Elapsed time of a worker whose process is up: re-renders on the shared clock (one second), so
 * only this small component ticks, never the whole card, board or panel.
 */
function TickingElapsed({ startedAt }: { startedAt: number | null }) {
  const now = useNow();
  return <>{formatElapsed(startedAt, null, now)}</>;
}

function Elapsed({ worker }: { worker: WorkerView }) {
  if (isTicking(worker.state)) {
    return <TickingElapsed startedAt={worker.started_at} />;
  }
  // Ended workers show their run time; one that never ended (interrupted) has none to show.
  return <>{worker.ended_at === null ? "-" : formatElapsed(worker.started_at, worker.ended_at, 0)}</>;
}

/**
 * Elapsed time, tokens and cost of a worker, with "(est.)" until the provider's final numbers (rule 13).
 * `stacked` (the board card) keeps two fixed lines, time and cost then tokens, so a narrow card does
 * not change height as the counts grow; otherwise they share one line that wraps when it must.
 */
export function WorkerNumbers({
  worker,
  stacked = false,
  className,
}: {
  worker: WorkerView;
  stacked?: boolean;
  className?: string;
}) {
  if (worker.state === "queued") {
    return <span className={cx(styles.numbers, className)}>{WAITING_FOR_SLOT}</span>;
  }
  if (neverStarted(worker)) {
    // An interrupted one has the card's and panel's interrupted note instead.
    return worker.state === "cancelled" ? (
      <span className={cx(styles.numbers, className)}>{CANCELLED_BEFORE_START}</span>
    ) : null;
  }
  const tokens = formatCardTokens(worker.usage, worker.usage_final);
  const cost = formatWorkerCost(worker.cost_usd, worker.cost_final);
  // Failed before its first message: no counts and no cost to show.
  const nothing = worker.cost_usd === null && !worker.usage_final && worker.usage.input + worker.usage.output === 0;
  return (
    <span className={cx(styles.numbers, stacked && styles.stacked, "tabular", className)}>
      <span className={styles.elapsed}>
        <span className="visually-hidden">Elapsed </span>
        <Elapsed worker={worker} />
      </span>
      {nothing ? (
        <span className={styles.cost}>{NO_USAGE}</span>
      ) : (
        <>
          <span className={styles.tokens}>
            <span className="visually-hidden">Tokens </span>
            {tokens}
          </span>
          <span className={styles.cost}>
            <span className="visually-hidden">Cost </span>
            {cost}
          </span>
        </>
      )}
    </span>
  );
}
