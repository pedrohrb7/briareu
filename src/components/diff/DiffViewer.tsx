import { useId, useMemo, useState, type KeyboardEvent, type ReactNode } from "react";

import type { CodeDiff } from "../../bindings/CodeDiff";
import type { FolderRef } from "../../bindings/FolderRef";
import { formatNumber } from "../../lib/format";
import { Button } from "../../ui/Button";
import { ArrowDownIcon, ArrowUpIcon } from "../../ui/icons";
import { CodeRegion, type ScrollTarget } from "./CodeRegion";
import { buildTextModel, folderRefs, modeInHeader, stepBlock, visibleText, type TextBody } from "./diffModel";
import styles from "./DiffViewer.module.css";
import {
  BINARY,
  CODE_CHANGES_LABEL,
  NEXT_CHANGE,
  NO_CHANGES_POSITION,
  NO_TEXT_CHANGE,
  OPEN_FOLDER,
  OPEN_ORCHESTRATION_FOLDER,
  OPEN_USER_FOLDER,
  OPEN_WORKER_FOLDER,
  PREVIOUS_CHANGE,
  REPLACED_NOTE,
  RENAMED_UNCHANGED,
  SHOW_CHANGES_ONLY,
  SHOW_WHOLE_FILE,
  SYMLINK,
  TOO_LARGE,
  TOO_LARGE_LINES,
  TOO_LARGE_PREVIEW,
  TOO_LARGE_SIZE,
  UNAVAILABLE,
  UNAVAILABLE_REASON,
  WHAT,
  changePosition,
  changesCount,
  RENAMED_SENTENCE,
  changedLines,
  cutNote,
  headerSpoken,
  modeOnly,
  modeToo,
  onlyLineEndings,
  sizes,
  submodule,
  symlinkAfter,
  symlinkBefore,
  FILE_LIST_NOTE_RENAMED,
} from "./messages";

export interface DiffViewerProps {
  diff: CodeDiff;
  /** Replaces the header's word for what happens to the file ("Combined with your edits"). */
  what?: string;
  /** Shows the button for the whole file (when the diff says it is available) and asks for the other view. */
  onToggleWholeFile?: (whole: boolean) => void;
  /** Called by the Open folder button of a file that is too large to show; the button is left out without it. */
  onOpenFolder?: (folder: FolderRef) => void;
  /** A line above the body, such as the note of rule 44. */
  note?: ReactNode;
}

/** The sentence of RENAMED_SENTENCE with both paths in monospace, wherever the language puts them. */
function renamedSentence(oldPath: string, path: string): ReactNode[] {
  return RENAMED_SENTENCE.split(/(\{old\}|\{new\})/).map((part, index) =>
    part === "{old}" || part === "{new}" ? (
      <span key={index} className="mono">
        {part === "{old}" ? oldPath : path}
      </span>
    ) : (
      part
    ),
  );
}

/**
 * One file's changes, read-only (rule 46): the header says what happens to the file, the body
 * shows the text, or the one sentence of a file that has no text diff (spec Design 16.1 and 16.3).
 */
export function DiffViewer({ diff, what, onToggleWholeFile, onOpenFolder, note }: DiffViewerProps) {
  const headingId = useId();
  const word = what ?? WHAT[diff.change];
  const counts = diff.added !== null && diff.removed !== null;
  // A name can hold control and bidirectional characters that would reorder what the user reads.
  const path = visibleText(diff.path);
  const oldPath = diff.old_path === null ? null : visibleText(diff.old_path);

  return (
    <section className={styles.viewer} aria-labelledby={headingId} tabIndex={-1} data-diff-root="">
      <header className={styles.header}>
        <div className={styles.title}>
          <h3
            id={headingId}
            className={styles.path}
            aria-label={headerSpoken(path, word, diff.added, diff.removed)}
            title={path}
          >
            {path}
          </h3>
          <span className={styles.what} aria-hidden="true">
            {word}
          </span>
          {counts ? (
            <span className={styles.counts} aria-hidden="true">
              <span className={styles.plus}>{`+${formatNumber(diff.added ?? 0)}`}</span>
              <span className={styles.minus}>{`-${formatNumber(diff.removed ?? 0)}`}</span>
            </span>
          ) : null}
        </div>
        {oldPath !== null ? (
          <p className={styles.sub}>
            <span className="visually-hidden">{FILE_LIST_NOTE_RENAMED(oldPath, path)}</span>
            <span aria-hidden="true">
              {renamedSentence(oldPath, path)}
            </span>
          </p>
        ) : null}
        {modeInHeader(diff) && diff.mode !== null ? (
          <p className={styles.sub}>{modeToo(diff.mode.executable)}</p>
        ) : null}
      </header>
      {note === undefined ? null : <div className={styles.noteLine}>{note}</div>}
      <Body diff={diff} onToggleWholeFile={onToggleWholeFile} onOpenFolder={onOpenFolder} />
    </section>
  );
}

interface BodyProps {
  diff: CodeDiff;
  onToggleWholeFile: ((whole: boolean) => void) | undefined;
  onOpenFolder: ((folder: FolderRef) => void) | undefined;
}

function Body({ diff, onToggleWholeFile, onOpenFolder }: BodyProps) {
  const { body } = diff;
  const oldSize = diff.old?.size ?? null;
  const newSize = diff.new?.size ?? null;
  switch (body.kind) {
    case "text":
      return <TextView diff={diff} body={body} onToggleWholeFile={onToggleWholeFile} />;
    case "no_text_change":
      return (
        <Message lead={diff.change === "renamed" ? RENAMED_UNCHANGED : diff.mode !== null ? modeOnly(diff.mode.executable) : NO_TEXT_CHANGE} />
      );
    case "line_endings":
      return <Message lead={onlyLineEndings(body.from, body.to)} />;
    case "binary":
      return <Message lead={BINARY} detail={sizes(oldSize, newSize)} />;
    case "symlink":
      return (
        <Message lead={SYMLINK}>
          {body.old_target === null ? null : <p className="mono">{symlinkBefore(visibleText(body.old_target))}</p>}
          {body.new_target === null ? null : <p className="mono">{symlinkAfter(visibleText(body.new_target))}</p>}
        </Message>
      );
    case "submodule":
      return <Message lead={submodule(body.old_commit, body.new_commit)} />;
    case "too_large": {
      const folders = onOpenFolder === undefined ? [] : folderRefs(body);
      const reason =
        body.reason === "changed_lines" ? TOO_LARGE_LINES : body.reason === "version_size" ? TOO_LARGE_SIZE : TOO_LARGE_PREVIEW;
      const detail = [sizes(oldSize, newSize), body.reason === "changed_lines" ? changedLines(diff.added, diff.removed) : ""]
        .filter((part) => part !== "")
        .join(" ");
      return (
        <Message lead={TOO_LARGE} detail={`${reason} ${detail}`.trim()}>
          {folders.length === 0 ? null : (
            <div className={styles.actions}>
              {folders.map((folder) => (
                <Button
                  key={folder.kind === "worker" ? `worker:${folder.worker_id}` : folder.kind}
                  size="sm"
                  onClick={() => {
                    onOpenFolder?.(folder);
                  }}
                >
                  {folders.length === 1 ? OPEN_FOLDER : folderLabel(folder)}
                </Button>
              ))}
            </div>
          )}
        </Message>
      );
    }
    case "unavailable":
      return (
        <Message lead={UNAVAILABLE} detail={UNAVAILABLE_REASON[body.reason]}>
          {body.message === "" ? null : <p className={styles.reason}>{body.message}</p>}
        </Message>
      );
  }
}

function folderLabel(folder: FolderRef): string {
  switch (folder.kind) {
    case "user_folder":
      return OPEN_USER_FOLDER;
    case "worker":
      return OPEN_WORKER_FOLDER;
    case "orchestration":
      return OPEN_ORCHESTRATION_FOLDER;
  }
}

/** The one-sentence body of a file with no text diff. */
function Message({ lead, detail, children }: { lead: string; detail?: string; children?: ReactNode }) {
  return (
    <div className={styles.state}>
      <p className={styles.lead}>{lead}</p>
      {detail === undefined || detail === "" ? null : <p className={styles.detail}>{detail}</p>}
      {children}
    </div>
  );
}

interface TextViewProps {
  diff: CodeDiff;
  body: TextBody;
  onToggleWholeFile: ((whole: boolean) => void) | undefined;
}

function TextView({ diff, body, onToggleWholeFile }: TextViewProps) {
  const model = useMemo(() => buildTextModel(body), [body]);
  const [current, setCurrent] = useState<number | null>(null);
  const [target, setTarget] = useState<ScrollTarget | null>(null);
  const total = model.blocks.length;

  function go(direction: 1 | -1): void {
    const next = stepBlock(current, total, direction);
    if (next !== null) {
      setCurrent(next);
      setTarget({ block: next });
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    if (event.altKey && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      go(event.key === "ArrowDown" ? 1 : -1);
    }
  }

  const canToggle = body.whole_file_available || body.whole_file;
  const notes = [
    body.replaced_characters > 0 ? REPLACED_NOTE : null,
    body.lines_cut > 0 ? cutNote(body.lines_cut) : null,
  ].filter((note): note is string => note !== null);

  return (
    <div className={styles.text} onKeyDown={onKeyDown}>
      <div className={styles.bar}>
        <span className={styles.position} aria-live="polite">
          {total === 0 ? NO_CHANGES_POSITION : current === null ? changesCount(total) : changePosition(current, total)}
        </span>
        <Button
          size="sm"
          variant="ghost"
          icon={<ArrowUpIcon />}
          disabled={total === 0}
          aria-keyshortcuts="Alt+ArrowUp"
          onClick={() => {
            go(-1);
          }}
        >
          {PREVIOUS_CHANGE}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          icon={<ArrowDownIcon />}
          disabled={total === 0}
          aria-keyshortcuts="Alt+ArrowDown"
          onClick={() => {
            go(1);
          }}
        >
          {NEXT_CHANGE}
        </Button>
        {onToggleWholeFile !== undefined && canToggle ? (
          <Button
            size="sm"
            onClick={() => {
              onToggleWholeFile(!body.whole_file);
            }}
          >
            {body.whole_file ? SHOW_CHANGES_ONLY : SHOW_WHOLE_FILE}
          </Button>
        ) : null}
      </div>
      {notes.length === 0 ? null : <p className={styles.sub}>{notes.join(" ")}</p>}
      <CodeRegion model={model} label={CODE_CHANGES_LABEL(visibleText(diff.path))} current={current} target={target} />
    </div>
  );
}
