import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import type { OrchestrationId } from "../bindings/OrchestrationId";
import { OrchestrationStateBadge } from "../components/orchestrations/OrchestrationStateBadge";
import { selectWorkersOf } from "../lib/appStore";
import { formatTotalCost, formatTotalTokens, shortSha } from "../lib/format";
import { Button } from "../ui/Button";
import { AlertIcon } from "../ui/icons";
import { Spinner } from "../ui/Spinner";
import { StateBadge } from "../ui/StateBadge";
import styles from "./OrchestrationPage.module.css";

/**
 * A stand-in for the orchestration view until step 15 builds the header and the board: it shows
 * what the summary and the workers already hold, so opening an orchestration never dead-ends.
 */
export function OrchestrationPage({ id }: { id: OrchestrationId }) {
  const store = useAppStoreApi();
  const summary = useAppStore((state) => state.orchestrations.get(id));
  const detail = useAppStore((state) => state.details.get(id));
  const workers = useAppStore((state) => selectWorkersOf(state, id), shallowArrayEqual);

  if (summary === undefined) {
    if (detail?.status === "error") {
      return (
        <section className={styles.page}>
          <p className={styles.problem} role="alert">
            <AlertIcon />
            <span>Could not open this orchestration.</span>
          </p>
          {detail.error === null ? null : <p className={styles.reason}>{detail.error.message}</p>}
          <div>
            <Button
              onClick={() => {
                store.selectView({ kind: "home" });
              }}
            >
              Back to the list
            </Button>
          </div>
        </section>
      );
    }
    if (detail?.status === "not_found") {
      return (
        <section className={styles.page}>
          <h1 className={styles.goal}>Orchestration not found</h1>
          <p className={styles.muted}>It may have been removed from this data folder.</p>
        </section>
      );
    }
    return (
      <section className={styles.page} aria-busy="true">
        <p className={styles.muted} role="status">
          <Spinner /> Loading orchestration...
        </p>
      </section>
    );
  }

  return (
    <section className={styles.page} aria-labelledby="orchestration-goal">
      <header className={styles.header}>
        <h1 id="orchestration-goal" className={styles.goal}>
          {summary.goal}
        </h1>
        <div className={styles.meta}>
          <OrchestrationStateBadge state={summary.state} />
          <span className="mono">
            {summary.base_ref === null
              ? shortSha(summary.base_commit)
              : `${shortSha(summary.base_commit)} on ${summary.base_ref}`}
          </span>
        </div>
        <dl className={styles.totals}>
          <div>
            <dt>Cost</dt>
            <dd className="tabular">{formatTotalCost(summary.totals)}</dd>
          </div>
          <div>
            <dt>Tokens</dt>
            <dd className="tabular">{formatTotalTokens(summary.totals)}</dd>
          </div>
        </dl>
      </header>
      {workers.length > 0 ? (
        <ul className={styles.workers} aria-label="Workers">
          {workers.map((worker) => (
            <li key={worker.id} className={styles.worker}>
              <span className={styles.workerTitle} title={worker.title}>
                {worker.title}
              </span>
              <StateBadge state={worker.state} />
            </li>
          ))}
        </ul>
      ) : null}
      <p className={styles.muted}>The board is coming in the next step.</p>
    </section>
  );
}
