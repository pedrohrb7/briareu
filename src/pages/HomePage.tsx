import { DelegationIllustration } from "../components/home/DelegationIllustration";
import { useAppStore, useAppStoreApi } from "../hooks/useAppStore";
import { Button } from "../ui/Button";
import { PlusIcon } from "../ui/icons";
import styles from "./HomePage.module.css";

/** The main area when nothing is open: the empty state, or a nudge to pick an orchestration. */
export function HomePage() {
  const store = useAppStoreApi();
  const loaded = useAppStore((state) => state.loaded);
  const count = useAppStore((state) => state.orchestrations.size);

  if (!loaded) {
    return null;
  }

  return (
    <section className={styles.emptyState} aria-labelledby="home-title">
      <DelegationIllustration className={styles.illustration} />
      {count === 0 ? (
        <>
          <h1 id="home-title" className={styles.title}>
            No orchestrations yet
          </h1>
          <p className={styles.description}>
            Run coding agents in parallel, each in its own git worktree, and see
            what every worker is doing, what it costs and what it changed.
          </p>
          <Button
            variant="primary"
            size="lg"
            icon={<PlusIcon />}
            onClick={() => {
              store.selectView({ kind: "new" });
            }}
          >
            Start your first orchestration
          </Button>
        </>
      ) : (
        <>
          <h1 id="home-title" className={styles.title}>
            Pick an orchestration
          </h1>
          <p className={styles.description}>
            Choose one from the list to see its workers, or start a new one.
          </p>
        </>
      )}
    </section>
  );
}
