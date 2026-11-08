import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { Button } from "../../ui/Button";
import { AlertIcon } from "../../ui/icons";
import { Spinner } from "../../ui/Spinner";
import { cx } from "../../ui/cx";
import styles from "./ConnectionBanner.module.css";

/** Shown while the store connects for the first time or cannot reach the core; hidden otherwise. */
export function ConnectionBanner() {
  const store = useAppStoreApi();
  const connection = useAppStore((state) => state.connection);
  const reason = useAppStore((state) => state.error?.message);

  if (connection === "error") {
    return (
      <div className={cx(styles.banner, styles.error)} role="alert">
        <AlertIcon />
        <div className={styles.text}>
          <p>Cannot reach the core. Trying again automatically.</p>
          {reason === undefined ? null : <p className={styles.reason}>{reason}</p>}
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
      <div className={cx(styles.banner, styles.info)} role="status">
        <Spinner />
        <p className={styles.text}>Connecting to the core...</p>
      </div>
    );
  }

  return null;
}
