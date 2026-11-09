import { useId } from "react";

import { shallowArrayEqual, useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { selectOrchestrationList } from "../../lib/appStore";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { Skeleton } from "../../ui/Skeleton";
import { LIST_HEADING, LIST_LOAD_ERROR, LIST_LOADING, LIST_NONE, LIST_RETRY } from "./messages";
import { OrchestrationRow } from "./OrchestrationRow";
import styles from "./OrchestrationList.module.css";

const SKELETON_ROWS = 4;

/** The sidebar list: loading skeleton, error with retry, empty text, or the rows, newest first. */
export function OrchestrationList() {
  const store = useAppStoreApi();
  const headingId = useId();
  const items = useAppStore(selectOrchestrationList, shallowArrayEqual);
  const loaded = useAppStore((state) => state.loaded);
  const failed = useAppStore((state) => state.connection === "error");
  const reason = useAppStore((state) => state.error?.message);
  const selectedId = useAppStore((state) => (state.view.kind === "orchestration" ? state.view.id : null));

  if (!loaded && failed) {
    return (
      <div className={styles.message} role="alert">
        <p className={styles.problem}>
          <Dot kind="danger" />
          <span>{LIST_LOAD_ERROR}</span>
        </p>
        {reason === undefined ? null : <p className={styles.reason}>{reason}</p>}
        <Button
          variant="secondary"
          onClick={() => {
            store.retry();
          }}
        >
          {LIST_RETRY}
        </Button>
      </div>
    );
  }

  if (!loaded) {
    return (
      <div className={styles.skeletons} aria-busy="true" aria-label={LIST_LOADING} role="status">
        {Array.from({ length: SKELETON_ROWS }, (_, index) => (
          <div className={styles.skeletonRow} key={index}>
            <Skeleton />
            <Skeleton className={styles.short} />
          </div>
        ))}
      </div>
    );
  }

  if (items.length === 0) {
    return (
      <section className={styles.section}>
        <h2 className={cx("label", styles.heading)}>{LIST_HEADING}</h2>
        <p className={styles.empty}>{LIST_NONE}</p>
      </section>
    );
  }

  return (
    <nav className={styles.section} aria-labelledby={headingId}>
      <h2 id={headingId} className={cx("label", styles.heading)}>
        {LIST_HEADING}
      </h2>
      <ul className={styles.list}>
        {items.map((summary) => (
          <li key={summary.id}>
            <OrchestrationRow
              summary={summary}
              selected={summary.id === selectedId}
              onSelect={(id) => {
                store.selectView({ kind: "orchestration", id });
              }}
            />
          </li>
        ))}
      </ul>
    </nav>
  );
}
