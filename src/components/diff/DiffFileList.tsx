import { useId, useState, type KeyboardEvent, type ReactNode, type Ref } from "react";

import { cx } from "../../ui/cx";
import styles from "./DiffFileList.module.css";
import { FILE_LIST_NOTE_RENAMED, KIND_WORDS } from "./messages";
import { visibleText } from "./diffModel";

export type DiffFileKind = keyof typeof KIND_WORDS;

export interface DiffFileItem {
  /** The path the diff is asked for, and the row's identity. */
  path: string;
  /** The path before a rename. */
  oldPath?: string | null;
  kind: DiffFileKind;
  /** A heading the row belongs to ("Added", "Conflicts"); consecutive rows with one group share its heading. */
  group?: string;
  /** A short line under the path, such as what both sides did to a conflicting file. */
  caption?: string;
}

interface DiffFileListProps {
  /** Names the list for assistive technology. */
  label: string;
  files: readonly DiffFileItem[];
  /** The file whose diff is shown. */
  selected: string | null;
  /** Enter or a click: show this file's diff. The pane then moves focus to it (rule 49). */
  onOpen: (path: string) => void;
  ref?: Ref<HTMLDivElement>;
}

/**
 * The path with its folder shrinking first, so the file name always shows. Characters that look
 * like layout or hide text are made visible (`visibleText`). A host sets `--path-size` and
 * `--path-leading` to size it.
 */
export function Path({ path, quiet = false, className }: { path: string; quiet?: boolean; className?: string }) {
  const shown = visibleText(path);
  const cut = shown.lastIndexOf("/") + 1;
  return (
    <span className={cx(styles.path, "mono", quiet && styles.quiet, className)} title={shown}>
      <span className={styles.folder}>{shown.slice(0, cut)}</span>
      <span className={styles.name}>{shown.slice(cut)}</span>
    </span>
  );
}

/**
 * The file list of a diff pane: one tab stop, a listbox moved with Up, Down, Home and End
 * (`aria-activedescendant`); Enter or a click shows the file (rule 49).
 */
export function DiffFileList({ label, files, selected, onOpen, ref }: DiffFileListProps) {
  const base = useId();
  const optionId = (index: number): string => `${base}-option-${String(index)}`;
  const selectedIndex = files.findIndex((file) => file.path === selected);
  const [cursor, setCursor] = useState(Math.max(0, selectedIndex));

  // The cursor follows the file the pane shows (adjusted while rendering, not in an effect).
  const [seen, setSeen] = useState(selectedIndex);
  if (seen !== selectedIndex) {
    setSeen(selectedIndex);
    if (selectedIndex >= 0) {
      setCursor(selectedIndex);
    }
  }
  const active = Math.min(cursor, Math.max(0, files.length - 1));

  function move(next: number): void {
    const index = Math.min(Math.max(next, 0), files.length - 1);
    setCursor(index);
    document.getElementById(optionId(index))?.scrollIntoView({ block: "nearest" });
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    switch (event.key) {
      case "ArrowDown":
        event.preventDefault();
        move(active + 1);
        break;
      case "ArrowUp":
        event.preventDefault();
        move(active - 1);
        break;
      case "Home":
        event.preventDefault();
        move(0);
        break;
      case "End":
        event.preventDefault();
        move(files.length - 1);
        break;
      case "Enter": {
        const file = files[active];
        if (file !== undefined) {
          event.preventDefault();
          onOpen(file.path);
        }
        break;
      }
    }
  }

  const rows: ReactNode[] = [];
  let group: string | undefined;
  files.forEach((file, index) => {
    if (file.group !== undefined && file.group !== group) {
      const count = files.filter((other) => other.group === file.group).length;
      rows.push(
        <div key={`group-${file.group}`} role="presentation" className={cx("label", styles.group)}>
          {file.group} <span className="tabular">{count}</span>
        </div>,
      );
    }
    group = file.group;
    const kind = KIND_WORDS[file.kind];
    const renamed = file.oldPath !== undefined && file.oldPath !== null;
    rows.push(
      <div
        key={file.path}
        id={optionId(index)}
        role="option"
        aria-selected={file.path === selected}
        className={cx(styles.option, file.path === selected && styles.selected, index === active && styles.active)}
        onClick={() => {
          setCursor(index);
          onOpen(file.path);
        }}
      >
        <span className={cx(styles.kind, styles[file.kind])} aria-hidden="true">
          {kind.letter}
        </span>
        <span className="visually-hidden">
          {renamed ? FILE_LIST_NOTE_RENAMED(visibleText(file.oldPath ?? ""), visibleText(file.path)) : kind.word}{" "}
        </span>
        <span className={styles.body}>
          {renamed ? <Path path={file.oldPath ?? ""} quiet /> : null}
          <Path path={file.path} />
          {file.caption === undefined ? null : <span className={styles.caption}>{file.caption}</span>}
        </span>
      </div>,
    );
  });

  return (
    <div
      ref={ref}
      className={styles.list}
      role="listbox"
      aria-label={label}
      tabIndex={0}
      aria-activedescendant={files.length === 0 ? undefined : optionId(active)}
      onKeyDown={onKeyDown}
    >
      {rows}
    </div>
  );
}
