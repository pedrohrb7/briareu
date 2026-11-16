import type { ApplyView } from "../../bindings/ApplyView";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dialog } from "../../ui/Dialog";
import styles from "./UndoResult.module.css";
import { visibleText } from "../diff/diffModel";
import * as t from "./messages";

interface UndoResultProps {
  /** The undone apply; the dialog is closed while it is `null`. */
  apply: ApplyView | null;
  onClose: () => void;
}

/** What an undo did: the files put back, and the files left as they are with the reason (rule 13). */
export function UndoResult({ apply, onClose }: UndoResultProps) {
  const left = apply?.undo?.left ?? [];
  const restored = apply?.undo?.restored.length ?? 0;
  return (
    <Dialog
      open={apply !== null}
      title={apply === null ? "" : t.undidHeadline(apply)}
      onClose={onClose}
      footer={
        <Button variant="primary" onClick={onClose}>
          {t.CLOSE}
        </Button>
      }
    >
      <p>{t.restoredLine(restored)}</p>
      {left.length === 0 ? null : (
        <>
          <h3 className={styles.heading}>
            {t.UNDO_LEFT_LABEL} <span className="tabular">{left.length}</span>
          </h3>
          <ul className={styles.rows}>
            {left.map((file) => (
              <li key={file.path} className={styles.row}>
                <span className={cx("mono", styles.path)} title={visibleText(file.path)}>
                  {visibleText(file.path)}
                </span>
                <span className={styles.why}>{t.LEFT_REASON[file.reason]}</span>
              </li>
            ))}
          </ul>
          <p className={styles.note}>{t.UNDO_LEFT_NOTE}</p>
        </>
      )}
    </Dialog>
  );
}
