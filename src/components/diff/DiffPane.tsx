import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

import type { CodeDiff } from "../../bindings/CodeDiff";
import type { FolderRef } from "../../bindings/FolderRef";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Notice } from "../../ui/Notice";
import { Skeleton } from "../../ui/Skeleton";
import { Spinner } from "../../ui/Spinner";
import { DiffFileList, type DiffFileItem } from "./DiffFileList";
import styles from "./DiffPane.module.css";
import { DiffViewer } from "./DiffViewer";
import {
  BACK_TO_FILES,
  DIFF_ERROR,
  DIFF_LOADING,
  DIFF_NONE_SELECTED,
  DIFF_PREVIEW_EXPIRED,
  NO_FILES,
  REFRESH,
  RETRY,
} from "./messages";
import { useFileDiff } from "./useFileDiff";
import { escapeToList, viewerTarget } from "./useViewerFocus";

/** What a pane's `load` returns for one file. */
export interface FileDiffResult {
  diff: CodeDiff;
  /** Replaces the header's word ("Combined with your edits"). */
  what?: string;
  /** A line above the diff (the note of rule 44). */
  note?: string;
}

export interface DiffPaneProps {
  /** Names the file list. */
  listLabel: string;
  files: readonly DiffFileItem[];
  /** Reads one file's diff; rejects with an `ApiCallError`. Not called until a file is shown. */
  load: (path: string, wholeFile: boolean) => Promise<FileDiffResult>;
  /** A new value forgets every loaded diff (the token of a refreshed preview). */
  resetKey?: string;
  /**
   * `side`: the list beside the viewer (the dialogs). `stacked`: the list, then the viewer with
   * Back to files (the worker panel).
   */
  layout: "side" | "stacked";
  /** The file shown when the pane opens; without one, none is selected (rule 48). */
  initialPath?: string | null;
  /** Above the list in the `side` layout (the preview's "As of 14:05" and its Refresh). */
  listHeader?: ReactNode;
  /** Shown instead of the list when there are no files. */
  empty?: ReactNode;
  onOpenFolder?: (folder: FolderRef) => void;
  /** The preview of the pane expired: offers this as Refresh. */
  onRefresh?: () => void;
  className?: string;
}

type Focus = "viewer" | "list" | null;

/**
 * A file list with the viewer of the selected file (spec Design 16.9). Enter or a click on a file
 * shows it and moves focus to its diff; Escape in the viewer returns focus to the list and stops
 * there, so a dialog around the pane stays open (rule 49).
 */
export function DiffPane({
  listLabel,
  files,
  load,
  resetKey,
  layout,
  initialPath = null,
  listHeader,
  empty,
  onOpenFolder,
  onRefresh,
  className,
}: DiffPaneProps) {
  const [chosen, setSelected] = useState<string | null>(initialPath);
  // A new file list (a refreshed preview) may no longer hold the file that was shown.
  const selected = chosen !== null && files.some((file) => file.path === chosen) ? chosen : null;
  const [whole, setWhole] = useState(false);
  const [stackedView, setStackedView] = useState<"list" | "file">(initialPath === null ? "list" : "file");
  const [, setOpened] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const view = useRef<HTMLDivElement>(null);
  const pending = useRef<Focus>(null);
  const { state, retry } = useFileDiff<FileDiffResult>({ load, path: selected, wholeFile: whole, resetKey });

  const showList = layout === "side" || stackedView === "list";
  const showView = layout === "side" || stackedView === "file";

  // Focus moves once what it moves to is on screen: a file that is still loading keeps it waiting.
  useEffect(() => {
    if (pending.current === "list") {
      pending.current = null;
      list.current?.focus();
    } else if (pending.current === "viewer" && state.status !== "loading") {
      pending.current = null;
      const root = view.current;
      viewerTarget(root)?.focus();
    }
  });

  function open(path: string): void {
    setSelected(path);
    setWhole(false);
    setStackedView("file");
    pending.current = "viewer";
    // A file that is already shown changes no state: render anyway, so the focus effect runs.
    setOpened((count) => count + 1);
  }

  function backToList(): void {
    if (layout === "stacked") {
      pending.current = "list";
      setStackedView("list");
    } else {
      list.current?.focus();
    }
  }

  function onViewKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    escapeToList(event, backToList);
  }

  return (
    <div className={cx(styles.pane, layout === "side" ? styles.side : styles.stacked, className)}>
      {showList ? (
        <div className={styles.listColumn}>
          {layout === "side" ? listHeader : null}
          {files.length === 0 ? (
            <div className={styles.none}>{empty ?? NO_FILES}</div>
          ) : (
            <DiffFileList ref={list} label={listLabel} files={files} selected={selected} onOpen={open} />
          )}
        </div>
      ) : null}
      {showView ? (
        <div ref={view} className={styles.view} tabIndex={-1} onKeyDown={onViewKeyDown}>
          {layout === "stacked" ? (
            <div className={styles.back}>
              <Button size="sm" variant="ghost" onClick={backToList}>
                {BACK_TO_FILES}
              </Button>
            </div>
          ) : null}
          <Content
            selected={selected}
            state={state}
            whole={whole}
            onWholeFile={setWhole}
            onOpenFolder={onOpenFolder}
            onRetry={retry}
            onRefresh={onRefresh}
          />
        </div>
      ) : null}
    </div>
  );
}

interface ContentProps {
  selected: string | null;
  state: ReturnType<typeof useFileDiff<FileDiffResult>>["state"];
  whole: boolean;
  onWholeFile: (whole: boolean) => void;
  onOpenFolder: ((folder: FolderRef) => void) | undefined;
  onRetry: () => void;
  onRefresh: (() => void) | undefined;
}

function Content({ selected, state, whole, onWholeFile, onOpenFolder, onRetry, onRefresh }: ContentProps) {
  switch (state.status) {
    case "idle":
      return (
        <div className={styles.placeholder}>
          <p>{selected === null ? DIFF_NONE_SELECTED : ""}</p>
        </div>
      );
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
        <div className={styles.placeholder}>
          <Notice tone={state.expired ? "warning" : "danger"} title={state.expired ? DIFF_PREVIEW_EXPIRED : DIFF_ERROR} role="alert">
            {state.expired ? null : <p className={styles.reason}>{state.error.message}</p>}
          </Notice>
          <div>
            {state.expired ? (
              onRefresh === undefined ? null : (
                <Button size="sm" onClick={onRefresh}>
                  {REFRESH}
                </Button>
              )
            ) : (
              <Button size="sm" onClick={onRetry}>
                {RETRY}
              </Button>
            )}
          </div>
        </div>
      );
    case "ready":
      return (
        <DiffViewer
          key={`${state.value.diff.path}:${String(whole)}`}
          diff={state.value.diff}
          what={state.value.what}
          note={state.value.note}
          onToggleWholeFile={onWholeFile}
          onOpenFolder={onOpenFolder}
        />
      );
  }
}
