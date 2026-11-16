import type { CleanupReport } from "../../bindings/CleanupReport";
import { useNow } from "../../hooks/useNow";
import { formatNumber, formatPlural, formatRelative } from "../../lib/format";
import { Notice } from "../../ui/Notice";
import { Spinner } from "../../ui/Spinner";
import {
  approvedAgo,
  CLEANING_UP,
  CLEANUP_ERRORS,
  CLEANUP_ERRORS_HELP,
  CLEANUP_NOTHING,
  cleanupDone,
  cleanupDoneOne,
  nothingCommittedOn,
} from "./messages";
import styles from "./CompletedView.module.css";

interface CleanupResultProps {
  /** When the user approved the result. */
  approvedAt: number | null;
  /** The branch the orchestration started on; the result says nothing was committed there. */
  baseRef: string | null;
  /** `null` while the clean-up runs. */
  cleanup: CleanupReport | null;
}

/** "You approved the result 2 minutes ago. The 6 worker worktrees and branches were removed; ..." */
export function CleanupResult({ approvedAt, baseRef, cleanup }: CleanupResultProps) {
  const now = useNow();
  const approved = approvedAt === null ? null : approvedAgo(formatRelative(approvedAt, now));
  if (cleanup === null) {
    return (
      <p className={styles.prose} role="status">
        {approved === null ? null : `${approved} `}
        <span className={styles.inlineStatus}>
          <Spinner /> {CLEANING_UP}
        </span>
      </p>
    );
  }
  // The orchestration branch stays, so every deleted branch is a worker's.
  const workers = cleanup.deleted_branches.length;
  const cleaned = workers === 0 ? CLEANUP_NOTHING : workers === 1 ? cleanupDoneOne : cleanupDone(formatNumber(workers));
  const done = baseRef === null ? cleaned : `${cleaned} ${nothingCommittedOn(baseRef)}`;
  return (
    <>
      <p className={styles.prose}>{approved === null ? done : `${approved} ${done}`}</p>
      {cleanup.errors.length === 0 ? null : (
        <Notice tone="warning" title={formatPlural(cleanup.errors.length, CLEANUP_ERRORS)}>
          <ul className={styles.errors}>
            {cleanup.errors.map((error) => (
              <li key={error.target}>
                <span className="mono">{error.target}</span>: {error.message}
              </li>
            ))}
          </ul>
          <p className={styles.quiet}>{CLEANUP_ERRORS_HELP}</p>
        </Notice>
      )}
    </>
  );
}
