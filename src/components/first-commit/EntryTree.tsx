import { useId, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";

import type { FirstCommitEntries } from "../../bindings/FirstCommitEntries";
import type { FirstCommitEntry } from "../../bindings/FirstCommitEntry";
import type { FlaggedEntry } from "../../bindings/FlaggedEntry";
import { toApiCallError } from "../../lib/transport";
import { ChevronDownIcon } from "../../ui/icons";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { visibleText } from "../diff/diffModel";
import { flagsByPath, flattenTree, formatEntrySize, type ChildState, type TreeRow } from "./firstCommitModel";
import styles from "./EntryTree.module.css";
import * as t from "./messages";

/** Rows drawn beyond the visible ones on each side. */
const OVERSCAN = 8;
/** Rows drawn while the tree has no measured height yet. */
const FALLBACK_ROWS = 40;
/** The row height when the token cannot be read (before styles load). */
const FALLBACK_ROW_PX = 28;

interface EntryTreeProps {
  /** The top level of the commit's tree (`FirstCommitPreview.top`). */
  top: readonly FirstCommitEntry[];
  flagged: readonly FlaggedEntry[];
  /** One folder's entries (`getFirstCommitEntries`); a `preview_expired` rejection shows the out-of-date row. */
  loadFolder: (dir: string) => Promise<FirstCommitEntries>;
  /** What sits above the rows: "As of HH:MM" and Refresh. */
  header?: ReactNode;
}

function readRowHeight(element: HTMLElement): number {
  const value = parseFloat(getComputedStyle(element).getPropertyValue("--size-row-sm"));
  return Number.isFinite(value) && value > 0 ? value : FALLBACK_ROW_PX;
}

/** The words a screen reader hears for an entry row: "src, folder, 96 files, 3.1 MB, collapsed". */
function entryLabel(row: Extract<TreeRow, { kind: "entry" }>, flag: FlaggedEntry["kind"] | undefined): string {
  const { entry } = row;
  const parts: string[] = [visibleText(entry.name), t.entryKind(entry.kind)];
  if (entry.kind === "folder") {
    parts.push(t.filesCount(entry.files));
  }
  parts.push(formatEntrySize(entry.bytes, flag === "large_file"));
  if (row.expanded !== null) {
    parts.push(row.expanded ? "expanded" : "collapsed");
  }
  if (flag !== undefined) {
    parts.push(t.flagReason(flag));
  }
  return parts.join(", ");
}

/**
 * The files of the first commit as a tree (spec Design 17.10): one tab stop with
 * `aria-activedescendant`; Up, Down, Home and End move; Right expands a folder or goes to its first
 * child; Left collapses or goes to the parent; Enter toggles. A folder's children are asked when it
 * first opens. Rows have one height and only the ones in view are drawn, because a folder can hold
 * thousands of entries. Paths go through the control and bidirectional-override mapping.
 */
export function EntryTree({ top, flagged, loadFolder, header }: EntryTreeProps) {
  const base = useId();
  const scroller = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const [children, setChildren] = useState<ReadonlyMap<string, ChildState>>(new Map());
  const [cursor, setCursor] = useState<string | null>(top[0]?.path ?? null);
  const [rowPx, setRowPx] = useState(FALLBACK_ROW_PX);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);
  const flags = flagsByPath(flagged);

  const rows = flattenTree(top, expanded, children);
  const cursorIndex = Math.max(
    0,
    rows.findIndex((row) => row.key === cursor),
  );
  const rowId = (index: number): string => `${base}-row-${String(index)}`;

  useLayoutEffect(() => {
    const element = scroller.current;
    if (element === null) {
      return;
    }
    setRowPx(readRowHeight(element));
    setViewport(element.clientHeight);
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(() => {
      setViewport(element.clientHeight);
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }, []);

  function open(folder: string): void {
    const known = children.get(folder);
    if (known !== undefined && known.status !== "failed") {
      return;
    }
    setChildren((current) => new Map(current).set(folder, { status: "loading" }));
    loadFolder(folder).then(
      (answer) => {
        setChildren((current) => new Map(current).set(folder, { status: "loaded", entries: answer.entries }));
      },
      (raw: unknown) => {
        const expired = toApiCallError(raw).error.code === "preview_expired";
        setChildren((current) => new Map(current).set(folder, { status: expired ? "expired" : "failed" }));
      },
    );
  }

  function expand(folder: string): void {
    setExpanded((current) => new Set(current).add(folder));
    open(folder);
  }

  function collapse(folder: string): void {
    setExpanded((current) => {
      const next = new Set(current);
      next.delete(folder);
      return next;
    });
  }

  function reveal(index: number): void {
    const element = scroller.current;
    if (element === null || viewport === 0) {
      return;
    }
    const rowTop = index * rowPx;
    if (rowTop < element.scrollTop) {
      element.scrollTop = rowTop;
    } else if (rowTop + rowPx > element.scrollTop + viewport) {
      element.scrollTop = rowTop + rowPx - viewport;
    }
    setScrollTop(element.scrollTop);
  }

  function moveTo(index: number): void {
    const row = rows[Math.min(Math.max(index, 0), rows.length - 1)];
    if (row !== undefined) {
      setCursor(row.key);
      reveal(rows.indexOf(row));
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    if (event.altKey || event.ctrlKey || event.metaKey) {
      return;
    }
    const row = rows[cursorIndex];
    if (row === undefined) {
      return;
    }
    const entry = row.kind === "entry" ? row : null;
    switch (event.key) {
      case "ArrowDown":
        moveTo(cursorIndex + 1);
        break;
      case "ArrowUp":
        moveTo(cursorIndex - 1);
        break;
      case "Home":
        moveTo(0);
        break;
      case "End":
        moveTo(rows.length - 1);
        break;
      case "ArrowRight":
        if (entry?.expanded === false) {
          expand(entry.key);
        } else if (entry?.expanded === true) {
          moveTo(cursorIndex + 1);
        }
        break;
      case "ArrowLeft":
        if (entry?.expanded === true) {
          collapse(entry.key);
        } else if (row.parent !== null) {
          moveTo(rows.findIndex((candidate) => candidate.key === row.parent));
        }
        break;
      case "Enter":
        if (entry?.expanded === true) {
          collapse(entry.key);
        } else if (entry?.expanded === false) {
          expand(entry.key);
        }
        break;
      default:
        return;
    }
    event.preventDefault();
  }

  const first = Math.max(0, Math.floor(scrollTop / rowPx) - OVERSCAN);
  const inView = viewport > 0 ? Math.ceil(viewport / rowPx) : FALLBACK_ROWS;
  const last = Math.min(rows.length - 1, Math.floor(scrollTop / rowPx) + inView + OVERSCAN);
  const drawn: ReactNode[] = [];
  for (let index = first; index <= last; index++) {
    const row = rows[index];
    if (row === undefined) {
      continue;
    }
    const current = index === cursorIndex;
    const style = { top: index * rowPx, height: rowPx, "--lvl": row.level } as CSSProperties;
    if (row.kind === "status") {
      drawn.push(
        <div
          key={row.key}
          id={rowId(index)}
          role="treeitem"
          aria-level={row.level + 1}
          className={cx(styles.row, styles.status, current && styles.current)}
          style={style}
          onClick={() => {
            setCursor(row.key);
          }}
        >
          <span className={styles.name}>{row.status === "loading" ? t.TREE_LOADING : row.status === "expired" ? t.TREE_EXPIRED : t.TREE_FAILED}</span>
        </div>,
      );
      continue;
    }
    const { entry } = row;
    const flag = flags.get(entry.path);
    const shown = visibleText(entry.name) + (entry.kind === "folder" ? "/" : "");
    drawn.push(
      <div
        key={row.key}
        id={rowId(index)}
        role="treeitem"
        aria-level={row.level + 1}
        aria-posinset={row.position}
        aria-setsize={row.siblings}
        {...(row.expanded === null ? {} : { "aria-expanded": row.expanded })}
        aria-label={entryLabel(row, flag)}
        className={cx(styles.row, current && styles.current)}
        style={style}
        onClick={() => {
          setCursor(row.key);
          if (row.expanded === true) {
            collapse(row.key);
          } else if (row.expanded === false) {
            expand(row.key);
          }
        }}
      >
        <span className={styles.entry} aria-hidden="true">
          <span className={cx(styles.chevron, row.expanded === false && styles.collapsed)}>{row.expanded === null ? null : <ChevronDownIcon />}</span>
          <span className={cx(styles.name, "mono")} title={visibleText(entry.path)}>
            {shown}
          </span>
          {flag === undefined ? null : <Dot kind="warning" className={styles.flag} />}
        </span>
        <span className={styles.count} aria-hidden="true">
          {entry.kind === "folder" ? t.filesCount(entry.files) : ""}
        </span>
        <span className={styles.count} aria-hidden="true">
          {formatEntrySize(entry.bytes, flag === "large_file")}
        </span>
      </div>,
    );
  }

  return (
    <div className={styles.tree}>
      {header === undefined ? null : <div className={styles.header}>{header}</div>}
      <div
        ref={scroller}
        className={styles.body}
        role="tree"
        tabIndex={0}
        aria-label={t.TREE_LABEL}
        aria-activedescendant={rows.length === 0 ? undefined : rowId(cursorIndex)}
        onKeyDown={onKeyDown}
        onScroll={(event) => {
          setScrollTop(event.currentTarget.scrollTop);
        }}
      >
        <div className={styles.rows} role="none" style={{ height: rows.length * rowPx }}>
          {drawn}
        </div>
      </div>
    </div>
  );
}
