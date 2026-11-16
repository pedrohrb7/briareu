import { useCallback, useMemo } from "react";

import type { BranchFile } from "../../bindings/BranchFile";
import type { ChangedFile } from "../../bindings/ChangedFile";
import type { ChangeSource } from "../../bindings/ChangeSource";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import styles from "./ChangesDialog.module.css";
import type { DiffFileItem } from "./DiffFileList";
import { DiffPane, type FileDiffResult } from "./DiffPane";
import { CHANGES_CLOSE, UNCOMMITTED_GONE_NOTE } from "./messages";
import { useOpenFolder } from "./useOpenFolder";

interface ChangesDialogProps {
  open: boolean;
  /** "Changes of s2 CSV formatter", "Files changed on the branch". */
  title: string;
  onClose: () => void;
  orchestrationId: OrchestrationId;
  /** The result to read: a worker's, or the orchestration branch of one summary. */
  source: ChangeSource;
  /** The result's changed files, as its list shows them. */
  files: readonly (ChangedFile | BranchFile)[];
  /** The file shown when the dialog opens (the branch file the user clicked). */
  initialPath?: string | null;
}

/** The status of a changed file as the file list draws it. */
function toItem(file: ChangedFile | BranchFile): DiffFileItem {
  return {
    path: file.path,
    oldPath: file.old_path ?? null,
    kind: file.status,
  };
}

/**
 * The wide dialog of the final review: a `DiffPane` over `get_change_diff`, for one worker's
 * result or for the files changed on the branch (spec Design 16.9). Nothing is kept after it closes.
 */
export function ChangesDialog({ open, title, onClose, orchestrationId, source, files, initialPath = null }: ChangesDialogProps) {
  const store = useAppStoreApi();
  const openFolder = useOpenFolder(orchestrationId);
  const items = useMemo(() => files.map(toItem), [files]);

  const load = useCallback(
    async (path: string, wholeFile: boolean): Promise<FileDiffResult> => {
      const result = await store.getChangeDiff({ orchestration_id: orchestrationId, source, path, whole_file: wholeFile });
      return { diff: result.diff, note: result.uncommitted_unavailable ? UNCOMMITTED_GONE_NOTE : undefined };
    },
    [store, orchestrationId, source],
  );

  return (
    <Dialog
      open={open}
      title={title}
      onClose={onClose}
      size="diff"
      footer={<Button onClick={onClose}>{CHANGES_CLOSE}</Button>}
    >
      <div className={styles.root}>
        <DiffPane
          layout="side"
          listLabel={title}
          files={items}
          load={load}
          initialPath={initialPath}
          resetKey={JSON.stringify(source)}
          onOpenFolder={openFolder}
        />
      </div>
    </Dialog>
  );
}
