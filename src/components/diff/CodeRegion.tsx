import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";

import { cx } from "../../ui/cx";
import styles from "./CodeRegion.module.css";
import type { LineRow, TextModel } from "./diffModel";
import { CONFLICT_MARKER_TAG } from "./messages";

/** Rows drawn beyond the visible ones on each side. */
const OVERSCAN = 20;
/** Rows drawn while the region has no measured height yet. */
const FALLBACK_ROWS = 60;
/** The row height when the token cannot be read (before styles load). */
const FALLBACK_ROW_PX = 16;

/** What the viewer asks the region to scroll to; a new object scrolls again, even to the same block. */
export interface ScrollTarget {
  block: number;
}

interface CodeRegionProps {
  model: TextModel;
  /** Names the scrollable region. */
  label: string;
  /** The block that is the current change, if any. */
  current: number | null;
  target: ScrollTarget | null;
}

function readRowHeight(element: HTMLElement): number {
  const value = parseFloat(getComputedStyle(element).getPropertyValue("--leading-mono-sm"));
  return Number.isFinite(value) && value > 0 ? value : FALLBACK_ROW_PX;
}

/**
 * The lines of one text diff, one column, no wrapping (long lines scroll sideways), windowed at a
 * fixed row height. Line numbers and the sign are not selectable, so copying takes the code only
 * (rule 46). The region takes focus and scrolls with the keys the browser gives a scroll area.
 */
export function CodeRegion({ model, label, current, target }: CodeRegionProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const [rowPx, setRowPx] = useState(FALLBACK_ROW_PX);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(0);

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

  // Scroll so the first row of the block sits a little below the top. Instant: nothing moves
  // under reduced motion (rule 51), and the jump is what Previous and Next promise.
  useLayoutEffect(() => {
    const element = scroller.current;
    const firstRow = target === null ? undefined : model.blocks[target.block];
    if (element === null || firstRow === undefined) {
      return;
    }
    const lead = Math.min(Math.floor(viewport / 3), 4 * rowPx);
    element.scrollTop = Math.max(0, firstRow * rowPx - lead);
    setScrollTop(element.scrollTop);
    // Only a new target scrolls.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target]);

  const count = model.rows.length;
  const first = Math.max(0, Math.floor(scrollTop / rowPx) - OVERSCAN);
  const rowsInView = viewport > 0 ? Math.ceil(viewport / rowPx) : FALLBACK_ROWS;
  const last = Math.min(count - 1, Math.floor(scrollTop / rowPx) + rowsInView + OVERSCAN);
  const visible: ReactNode[] = [];
  for (let index = first; index <= last; index++) {
    const row = model.rows[index];
    if (row !== undefined) {
      visible.push(
        <li
          key={row.key}
          className={styles.row}
          style={{ top: index * rowPx, height: rowPx }}
          aria-posinset={index + 1}
          aria-setsize={count}
        >
          {row.kind === "line" ? (
            <Line row={row} current={current} />
          ) : row.kind === "fold" ? (
            <span className={styles.fold}>{row.label}</span>
          ) : (
            <span className={styles.note}>{row.text}</span>
          )}
        </li>,
      );
    }
  }

  const listStyle: CSSProperties = {
    height: count * rowPx,
    minWidth: `calc(var(--size-diff-number) * 2 + var(--size-diff-sign) + ${String(model.maxChars)}ch + var(--space-8))`,
  };

  return (
    <div
      ref={scroller}
      className={styles.scroller}
      role="region"
      aria-label={label}
      tabIndex={0}
      data-diff-focus=""
      onScroll={(event) => {
        setScrollTop(event.currentTarget.scrollTop);
      }}
    >
      <ul className={styles.rows} style={listStyle}>
        {visible}
      </ul>
    </div>
  );
}

function Line({ row, current }: { row: LineRow; current: number | null }) {
  const { line } = row;
  const isCurrent = row.block !== null && row.block === current;
  const tone = line.marker ? styles.marker : line.kind === "added" ? styles.added : line.kind === "removed" ? styles.removed : styles.context;
  return (
    <span
      className={cx(
        styles.line,
        tone,
        isCurrent && styles.current,
        isCurrent && row.firstOfBlock && styles.currentFirst,
        isCurrent && row.lastOfBlock && styles.currentLast,
      )}
      data-kind={line.kind}
      data-marker={line.marker ? "" : undefined}
      data-current={isCurrent ? "" : undefined}
    >
      <span className={styles.number} data-gutter="" aria-hidden="true">
        {line.old_number}
      </span>
      <span className={styles.number} data-gutter="" aria-hidden="true">
        {line.new_number}
      </span>
      <span className={styles.sign} data-gutter="" aria-hidden="true">
        {line.kind === "added" ? "+" : line.kind === "removed" ? "-" : ""}
      </span>
      <span className={styles.text}>
        <span className={cx("visually-hidden", styles.spoken)}>
          {row.blockSpoken === null ? "" : `${row.blockSpoken}. `}
          {row.spoken}{" "}
        </span>
        <code className={styles.code}>{row.display}</code>
        {row.tags.map((tag) => (
          <span key={tag} className={cx(styles.tag, tag === CONFLICT_MARKER_TAG && styles.markerTag)}>
            {tag}
          </span>
        ))}
      </span>
    </span>
  );
}
