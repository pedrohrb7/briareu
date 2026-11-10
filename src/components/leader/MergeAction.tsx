import { useEffect, useId, useState } from "react";

import type { MergeBlocker } from "../../bindings/MergeBlocker";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { emptyMergeState } from "../../lib/appState";
import { joinFacts, shortSha } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { Notice } from "../../ui/Notice";
import { Spinner } from "../../ui/Spinner";
import { useToast } from "../../ui/toastContext";
import {
  CHECK_AGAIN,
  DETACHED_START,
  MERGE_CHECKING,
  MERGE_CONFLICTS_HELP,
  MERGE_FAILED,
  MERGE_STATUS_FAILED,
  mergeButton,
  mergeConflicts,
  mergedInto,
  mergeHeading,
} from "./messages";
import styles from "./CompletedView.module.css";
import { blockerText, type BlockerText } from "./mergeBlocker";

function BlockerNotice({ text }: { text: BlockerText }) {
  return (
    <Notice tone={text.tone} title={text.title}>
      {text.mono === null ? null : <p className={styles.monoLine}>{text.mono}</p>}
      {text.help === null ? null : <p className={styles.quiet}>{text.help}</p>}
    </Notice>
  );
}

/**
 * "Merge into main" (completed.html): whether the orchestration branch can be merged into the
 * branch the orchestration started on, why not in words, and the merge itself. Nothing is drawn
 * for a detached start but the sentence that says so.
 */
export function MergeAction({ summary }: { summary: OrchestrationSummary }) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const headingId = useId();
  const id = summary.id;
  const target = summary.base_ref;
  const merge = useAppStore((state) => state.mergeStatus.get(id)) ?? emptyMergeState;
  const [merging, setMerging] = useState(false);
  // What the last Merge said, when it did not merge: a blocker found under the lock, or conflicts.
  const [refused, setRefused] = useState<{ blocker: MergeBlocker | null; conflicts: readonly string[] | null } | null>(null);

  useEffect(() => {
    if (target !== null) {
      store.loadMergeStatus(id);
    }
  }, [store, id, target]);

  if (target === null) {
    return <p className={styles.prose}>{DETACHED_START}</p>;
  }

  async function doMerge(): Promise<void> {
    setMerging(true);
    setRefused(null);
    try {
      const outcome = await store.mergeIntoBase(id);
      if (!outcome.merged) {
        setRefused({ blocker: outcome.blocker, conflicts: outcome.conflicts });
      }
    } catch (raw) {
      toasts.push({ tone: "error", message: MERGE_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setMerging(false);
    }
  }

  const status = merge.status;
  const mergedCommit = summary.merge?.commit ?? status?.merge_commit ?? null;
  const blocker = refused?.blocker ?? (status?.available === false ? status.blocker : null);
  const conflicts = refused?.conflicts ?? null;

  let body;
  if (mergedCommit !== null) {
    body = <Notice tone="success" title={mergedInto(target, shortSha(mergedCommit))} />;
  } else if (status === null && merge.error === null) {
    body = (
      <p className={styles.quiet} role="status">
        <Spinner /> {MERGE_CHECKING}
      </p>
    );
  } else {
    body = (
      <>
        {merge.error !== null && status === null ? (
          <Notice tone="danger" title={MERGE_STATUS_FAILED} role="alert">
            <p className={styles.quiet}>{merge.error.message}</p>
          </Notice>
        ) : null}
        {conflicts !== null && conflicts.length > 0 ? (
          <Notice tone="danger" title={mergeConflicts(target)} role="alert">
            <p className={styles.monoLine}>{joinFacts(conflicts)}</p>
            <p className={styles.quiet}>{MERGE_CONFLICTS_HELP}</p>
          </Notice>
        ) : blocker !== null && blocker.kind !== "already_merged" ? (
          <BlockerNotice text={blockerText(blocker, target)} />
        ) : null}
        <div className={styles.actions}>
          <Button
            variant="primary"
            pending={merging}
            disabled={status?.available !== true || refused !== null}
            onClick={() => {
              void doMerge();
            }}
          >
            {mergeButton(target)}
          </Button>
          {status?.available === true && refused === null ? null : (
            <Button
              pending={merge.loading}
              onClick={() => {
                setRefused(null);
                store.loadMergeStatus(id);
              }}
            >
              {CHECK_AGAIN}
            </Button>
          )}
        </div>
      </>
    );
  }

  return (
    <section className={styles.mergeSection} aria-labelledby={headingId}>
      <h2 id={headingId} className={styles.heading}>
        {mergeHeading(target)}
      </h2>
      {body}
    </section>
  );
}
