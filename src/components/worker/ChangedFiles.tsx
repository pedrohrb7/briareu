import { useCallback, useMemo } from "react";

import type { ChangedFile } from "../../bindings/ChangedFile";
import type { ChangeSource } from "../../bindings/ChangeSource";
import type { WorkerView } from "../../bindings/WorkerView";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { isCancellable } from "../../lib/board";
import type { DiffFileItem } from "../diff/DiffFileList";
import { DiffPane, type FileDiffResult } from "../diff/DiffPane";
import { UNCOMMITTED_GONE_NOTE } from "../diff/messages";
import { useOpenFolder } from "../diff/useOpenFolder";
import styles from "./ChangedFiles.module.css";
import { FILES_BASIS, FILES_EMPTY, FILES_LABEL, FILES_NOT_RECORDED, FILES_WHEN_ENDED } from "./messages";
import { EmptyState } from "./PanelState";

/** A file of the worker's list as the shared file list draws it (a rename shows both paths, Design 16.11). */
function toItem(file: ChangedFile): DiffFileItem {
  return { path: file.path, oldPath: file.old_path ?? null, kind: file.status };
}

/**
 * The Changed files tab (rules 16 and 28 to 30): the list from git after the worker ends, and the
 * diff of the selected file in its place, with Back to files. In both orchestration modes, before
 * Apply this result in a manual one.
 */
export function ChangedFiles({ worker }: { worker: WorkerView }) {
  const files = worker.changed_files;
  if (files === null) {
    return <EmptyState>{isCancellable(worker.state) ? FILES_WHEN_ENDED : FILES_NOT_RECORDED}</EmptyState>;
  }
  if (files.length === 0) {
    return <EmptyState>{FILES_EMPTY}</EmptyState>;
  }
  return <FilesWithDiffs worker={worker} files={files} />;
}

function FilesWithDiffs({ worker, files }: { worker: WorkerView; files: readonly ChangedFile[] }) {
  const store = useAppStoreApi();
  const openFolder = useOpenFolder(worker.orchestration_id);
  const items = useMemo(() => files.map(toItem), [files]);
  const source = useMemo<ChangeSource>(() => ({ kind: "worker", worker_id: worker.id }), [worker.id]);

  const load = useCallback(
    async (path: string, wholeFile: boolean): Promise<FileDiffResult> => {
      const result = await store.getChangeDiff({ orchestration_id: worker.orchestration_id, source, path, whole_file: wholeFile });
      return { diff: result.diff, note: result.uncommitted_unavailable ? UNCOMMITTED_GONE_NOTE : undefined };
    },
    [store, worker.orchestration_id, source],
  );

  return (
    <div className={styles.wrap}>
      <p className={styles.basis}>{FILES_BASIS}</p>
      <DiffPane
        layout="stacked"
        className={styles.pane}
        listLabel={FILES_LABEL}
        files={items}
        load={load}
        // What a diff reads changes when the folder goes away (committed work instead of the worktree).
        resetKey={`${worker.id}:${String(worker.worktree_exists)}`}
        onOpenFolder={openFolder}
      />
    </div>
  );
}
