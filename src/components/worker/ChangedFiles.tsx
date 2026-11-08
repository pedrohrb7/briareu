import type { ChangedFile } from "../../bindings/ChangedFile";
import type { WorkerView } from "../../bindings/WorkerView";
import { isCancellable } from "../../lib/board";
import { cx } from "../../ui/cx";
import styles from "./ChangedFiles.module.css";
import {
  FILE_STATUS,
  FILES_BASIS,
  FILES_EMPTY,
  FILES_LABEL,
  FILES_NOT_RECORDED,
  FILES_WHEN_ENDED,
} from "./messages";
import { EmptyState } from "./PanelState";

/** The path with its folder shrinking first, so the file name always shows ("middle" truncation). */
function Path({ path }: { path: string }) {
  const cut = path.lastIndexOf("/") + 1;
  return (
    <span className={cx(styles.path, "mono")} title={path}>
      <span className={styles.folder}>{path.slice(0, cut)}</span>
      <span className={styles.name}>{path.slice(cut)}</span>
    </span>
  );
}

function FileRow({ file }: { file: ChangedFile }) {
  const status = FILE_STATUS[file.status];
  return (
    <li className={styles.row}>
      <span className={cx(styles.status, styles[file.status])} title={status.word}>
        <span aria-hidden="true">{status.letter}</span>
        <span className="visually-hidden">{status.word}</span>
      </span>
      <Path path={file.path} />
    </li>
  );
}

/** The Changed files tab (rule 16): from git, after the worker ends. */
export function ChangedFiles({ worker }: { worker: WorkerView }) {
  const files = worker.changed_files;
  if (files === null) {
    return <EmptyState>{isCancellable(worker.state) ? FILES_WHEN_ENDED : FILES_NOT_RECORDED}</EmptyState>;
  }
  if (files.length === 0) {
    return <EmptyState>{FILES_EMPTY}</EmptyState>;
  }
  return (
    <div className={styles.wrap}>
      <p className={styles.basis}>{FILES_BASIS}</p>
      <ul className={styles.list} aria-label={FILES_LABEL}>
        {files.map((file) => (
          <FileRow key={file.path} file={file} />
        ))}
      </ul>
    </div>
  );
}
