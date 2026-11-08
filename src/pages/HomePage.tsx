import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { selectOrchestrationList } from "../lib/appStore";
import { formatPlural, formatTotalCost } from "../lib/format";
import { OrchestrationStateText } from "../components/orchestrations/OrchestrationStateText";
import { Button } from "../ui/Button";
import { cx } from "../ui/cx";
import { PlusIcon } from "../ui/icons";
import styles from "./HomePage.module.css";

const RUNNING_COUNT = {
  one: "{count} orchestration running",
  other: "{count} orchestrations running",
} as const;

/** The main area when nothing is open: the empty state on a first run, or Home with the recent orchestrations. */
export function HomePage() {
  const store = useAppStoreApi();
  const loaded = useAppStore((state) => state.loaded);
  const items = useAppStore(selectOrchestrationList, shallowArrayEqual);

  if (!loaded) {
    return null;
  }

  if (items.length === 0) {
    return (
      <div className={styles.emptyPage}>
        <section className={styles.emptyState} aria-labelledby="home-title">
          <div className={styles.copy}>
            <h1 id="home-title" className={styles.heading}>
              No orchestrations yet
            </h1>
            <p className={styles.description}>
              Write the subtasks, and each one runs as a worker in its own git worktree. Nothing is merged and nothing
              runs until you start it.
            </p>
          </div>
          <Button
            variant="primary"
            size="xl"
            icon={<PlusIcon />}
            onClick={() => {
              store.selectView({ kind: "new" });
            }}
          >
            Start your first orchestration
          </Button>
        </section>
      </div>
    );
  }

  const running = items.filter((item) => item.state === "running").length;
  return (
    <section className={styles.home} aria-labelledby="home-title">
      <header className={styles.header}>
        <h1 id="home-title" className={styles.title}>
          Home
        </h1>
        <p className={styles.meta}>{running === 0 ? "Nothing is running" : formatPlural(running, RUNNING_COUNT)}</p>
      </header>
      <div className={styles.block}>
        <h2 className="label">Start</h2>
        <div>
          <Button
            variant="primary"
            size="lg"
            icon={<PlusIcon />}
            onClick={() => {
              store.selectView({ kind: "new" });
            }}
          >
            New orchestration
          </Button>
        </div>
      </div>
      <div className={styles.block}>
        <h2 className="label">Recent</h2>
        <ul className={styles.recent}>
          {items.map((item) => (
            <li key={item.id}>
              <button
                type="button"
                className={styles.row}
                onClick={() => {
                  store.selectView({ kind: "orchestration", id: item.id });
                }}
              >
                <span className={styles.goal} title={item.goal}>
                  {item.goal}
                </span>
                <OrchestrationStateText summary={item} />
                <span className={cx(styles.cost, "tabular")}>{formatTotalCost(item.totals)}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
