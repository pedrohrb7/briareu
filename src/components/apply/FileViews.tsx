import { useCallback, useState } from "react";

import type { ApplyConflict } from "../../bindings/ApplyConflict";
import type { ApplyDiffView } from "../../bindings/ApplyDiffView";
import type { ApplyFileDiff } from "../../bindings/ApplyFileDiff";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { Button } from "../../ui/Button";
import { Notice } from "../../ui/Notice";
import { Skeleton } from "../../ui/Skeleton";
import { Spinner } from "../../ui/Spinner";
import { DiffViewer } from "../diff/DiffViewer";
import { DIFF_ERROR, DIFF_LOADING, DIFF_PREVIEW_EXPIRED, REFRESH, RETRY } from "../diff/messages";
import { visibleText } from "../diff/diffModel";
import { useFileDiff } from "../diff/useFileDiff";
import { useOpenFolder } from "../diff/useOpenFolder";
import styles from "./ApplyDialog.module.css";
import {
  agentsVersionAt,
  AGENTS_VERSION_DELETED,
  conflictSentence,
  KEEPS_YOURS_TITLE,
  MARKERS_TOO_LARGE_NOTE,
} from "./messages";

export type ConflictView = Exclude<ApplyDiffView, "write">;

interface FileViewsProps {
  orchestrationId: OrchestrationId;
  workerId: string | null;
  token: string;
  path: string;
  /** Which of the conflict's three views to show. */
  view: ConflictView;
  /** The preview is out of date: offers Refresh. */
  onRefresh: () => void;
  /** The confirmation step says a too large markers view can still be confirmed. */
  confirming?: boolean;
}

/**
 * One view of one conflicting file (rule 26): your change, the agents' change, or the file as the
 * markers would write it. Loads through `get_apply_diff`; the whole-file button asks for that one
 * view whole (rule 31). Remounted (keyed) for another file or tab, so it starts from the changes.
 */
export function FileViews({ orchestrationId, workerId, token, path, view, onRefresh, confirming = false }: FileViewsProps) {
  const store = useAppStoreApi();
  const openFolder = useOpenFolder(orchestrationId);
  const [whole, setWhole] = useState(false);
  const load = useCallback(
    (file: string, wholeFile: boolean): Promise<ApplyFileDiff> =>
      store.getApplyDiff({ orchestration_id: orchestrationId, worker_id: workerId, token, path: file, whole_file: wholeFile ? view : null }),
    [store, orchestrationId, workerId, token, view],
  );
  const { state, retry } = useFileDiff<ApplyFileDiff>({ load, path, wholeFile: whole, resetKey: token });

  switch (state.status) {
    case "idle":
      return null;
    case "loading":
      return (
        <div className={styles.placeholder} aria-busy="true">
          {state.visible ? (
            <>
              <p className={styles.status} role="status">
                <Spinner /> {DIFF_LOADING}
              </p>
              <Skeleton />
              <Skeleton />
            </>
          ) : null}
        </div>
      );
    case "error":
      return (
        <div className={styles.placeholder} tabIndex={-1} data-diff-focus="">
          <Notice tone={state.expired ? "warning" : "danger"} title={state.expired ? DIFF_PREVIEW_EXPIRED : DIFF_ERROR} role="alert">
            {state.expired ? null : <p className={styles.reason}>{state.error.message}</p>}
          </Notice>
          <div>
            <Button size="sm" onClick={state.expired ? onRefresh : retry}>
              {state.expired ? REFRESH : RETRY}
            </Button>
          </div>
        </div>
      );
    case "ready": {
      const file = state.value.view;
      if (file.kind !== "conflict") {
        return null;
      }
      if (view === "yours") {
        return <DiffViewer diff={file.yours} onToggleWholeFile={setWhole} onOpenFolder={openFolder} />;
      }
      if (view === "agents") {
        return <DiffViewer diff={file.agents} onToggleWholeFile={setWhole} onOpenFolder={openFolder} />;
      }
      if (file.markers.kind === "keeps_yours") {
        return <KeepsYours conflict={file.conflict} path={path} />;
      }
      return (
        <DiffViewer
          diff={file.markers.diff}
          onToggleWholeFile={setWhole}
          onOpenFolder={openFolder}
          note={confirming && file.markers.diff.body.kind === "too_large" ? MARKERS_TOO_LARGE_NOTE : undefined}
        />
      );
    }
  }
}

/** A file that keeps your version: why, and where the agents' version can be read. */
function KeepsYours({ conflict, path }: { conflict: ApplyConflict; path: string }) {
  return (
    <section className={styles.keeps} aria-label={visibleText(path)} role="status" tabIndex={-1} data-diff-focus="">
      <p className={styles.keepsTitle}>{KEEPS_YOURS_TITLE}</p>
      <p>{conflictSentence(conflict)}</p>
      <p>{conflict.agent_version === null ? AGENTS_VERSION_DELETED : agentsVersionAt(conflict.agent_version)}</p>
    </section>
  );
}
