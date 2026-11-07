import { DelegationIllustration } from "../components/home/DelegationIllustration";
import styles from "./HomePage.module.css";

export function HomePage() {
  return (
    <div className={styles.shell}>
      <header className={styles.header}>
        <span className={styles.brand}>Orquestra</span>
      </header>
      <main className={styles.main}>
        <section className={styles.emptyState} aria-labelledby="empty-title">
          <DelegationIllustration className={styles.illustration} />
          <h1 id="empty-title" className={styles.title}>
            No orchestrations yet
          </h1>
          <p className={styles.description}>
            Run coding agents in parallel, each in its own git worktree, and see
            what every worker is doing, what it costs and what it changed.
          </p>
        </section>
      </main>
    </div>
  );
}
