import { useRef } from "react";

import { formatNumber } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import styles from "./DirtyTreeDialog.module.css";

interface DirtyTreeDialogProps {
  open: boolean;
  /** How many paths have uncommitted changes; `paths` holds the first of them. */
  count: number;
  paths: readonly string[];
  onConfirm: () => void;
  onCancel: () => void;
}

/** Rule 4: uncommitted changes are not in the base commit; the user must confirm to go on. */
export function DirtyTreeDialog({ open, count, paths, onConfirm, onCancel }: DirtyTreeDialogProps) {
  const cancel = useRef<HTMLButtonElement>(null);
  const hidden = count - paths.length;
  return (
    <Dialog
      open={open}
      title="Uncommitted changes in the repository"
      onClose={onCancel}
      initialFocus={cancel}
      footer={
        <>
          <Button ref={cancel} variant="ghost" onClick={onCancel}>
            Cancel
          </Button>
          <Button variant="primary" onClick={onConfirm}>
            Start anyway
          </Button>
        </>
      }
    >
      <p>
        Workers start from the last commit, so these changes will not be in their worktrees. Your files are not touched.
      </p>
      <ul className={styles.paths} aria-label="Paths with uncommitted changes">
        {paths.map((path) => (
          <li key={path} className="mono" title={path}>
            {path}
          </li>
        ))}
      </ul>
      {hidden > 0 ? <p className={styles.more}>{`and ${formatNumber(hidden)} more`}</p> : null}
    </Dialog>
  );
}
