import type { ReactNode } from "react";

import type { ApiError } from "../../bindings/ApiError";
import { Button } from "../../ui/Button";
import { Notice } from "../../ui/Notice";
import { Skeleton } from "../../ui/Skeleton";
import { Spinner } from "../../ui/Spinner";
import styles from "./PanelState.module.css";
import { RETRY } from "./messages";

/** A tab's content while its first data loads: placeholder rows and a status line. */
export function LoadingState({ label }: { label: string }) {
  return (
    <div className={styles.state} aria-busy="true">
      <p className={styles.status} role="status">
        <Spinner /> {label}
      </p>
      <Skeleton />
      <Skeleton />
      <Skeleton />
    </div>
  );
}

/** A tab with nothing to show yet: one calm sentence. */
export function EmptyState({ children }: { children: ReactNode }) {
  return (
    <div className={styles.state}>
      <p className={styles.empty}>{children}</p>
    </div>
  );
}

/** What failed in words, the core's reason in mono, and a Retry button. */
export function ErrorState({ message, error, onRetry }: { message: string; error: ApiError; onRetry: () => void }) {
  return (
    <div className={styles.state}>
      <Notice tone="danger" title={message} role="alert">
        <p className={styles.reason}>{error.message}</p>
      </Notice>
      <div>
        <Button size="sm" onClick={onRetry}>
          {RETRY}
        </Button>
      </div>
    </div>
  );
}
