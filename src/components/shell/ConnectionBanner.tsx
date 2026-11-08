import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { Button } from "../../ui/Button";
import { Dot } from "../../ui/Dot";
import { Spinner } from "../../ui/Spinner";
import styles from "./ConnectionBanner.module.css";

/** Shown in the sidebar while the store connects for the first time or cannot reach the core; hidden otherwise. */
export function ConnectionBanner() {
  const store = useAppStoreApi();
  const connection = useAppStore((state) => state.connection);
  const reason = useAppStore((state) => state.error?.message);

  if (connection === "error") {
    return (
      <div className={styles.banner} role="alert">
        <div className={styles.head}>
          <Dot kind="danger" />
          <div className={styles.text}>
            <p>Cannot reach the core. Trying again automatically.</p>
            {reason === undefined ? null : <p className={styles.reason}>{reason}</p>}
          </div>
        </div>
        <Button
          size="sm"
          onClick={() => {
            store.retry();
          }}
        >
          Retry now
        </Button>
      </div>
    );
  }

  if (connection === "connecting") {
    return (
      <div className={styles.banner} role="status">
        <div className={styles.head}>
          <Spinner />
          <p className={styles.text}>Connecting to the core...</p>
        </div>
      </div>
    );
  }

  return null;
}
