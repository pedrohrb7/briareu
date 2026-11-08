import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useLayoutEffect, useRef, useState, type Key, type ReactNode } from "react";

import { Button } from "../../ui/Button";
import { ArrowDownIcon } from "../../ui/icons";
import { JUMP_TO_LATEST } from "./messages";
import styles from "./VirtualLog.module.css";

/** Rows rendered beyond the visible ones on each side (spec 9.4). */
const OVERSCAN = 10;
/** The first guess for a row's height; the real one replaces it once the row is measured. */
const ESTIMATED_ROW_PX = 56;
/** Within this distance of the end the list counts as "at the bottom". */
const BOTTOM_TOLERANCE_PX = 24;

interface VirtualLogProps {
  /** Names the scrollable region. */
  label: string;
  count: number;
  getItemKey: (index: number) => Key;
  renderRow: (index: number) => ReactNode;
  /** Called with the index of the last row rendered, to page more data in while the user scrolls. */
  onVisibleEnd?: (lastIndex: number) => void;
}

/**
 * A virtualized list that follows its tail: while the user is at the bottom, new rows keep the
 * view at the end; scrolling up stops that and shows "Jump to latest". Row heights are measured
 * (`measureElement`), so rows can grow, such as a result arriving under its command.
 */
export function VirtualLog({ label, count, getItemKey, renderRow, onVisibleEnd }: VirtualLogProps) {
  const scroller = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const lastTop = useRef(0);
  const [atBottom, setAtBottom] = useState(true);

  // TanStack Virtual returns functions that change identity every render; that is its design.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: () => ESTIMATED_ROW_PX,
    overscan: OVERSCAN,
    getItemKey,
  });
  const items = virtualizer.getVirtualItems();
  const total = virtualizer.getTotalSize();
  const lastIndex = items.at(-1)?.index ?? -1;

  // Follow the tail: after the rows or their heights changed, stay at the end.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (following.current && element !== null) {
      element.scrollTop = element.scrollHeight;
    }
  }, [count, total]);

  // The view can shrink or grow while following (the panel's summary gains a denial): stay at the end.
  useEffect(() => {
    const element = scroller.current;
    if (element === null || typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(() => {
      if (following.current) {
        element.scrollTop = element.scrollHeight;
      }
    });
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }, []);

  useEffect(() => {
    if (lastIndex >= 0) {
      onVisibleEnd?.(lastIndex);
    }
  }, [lastIndex, count, onVisibleEnd]);

  function onScroll(): void {
    const element = scroller.current;
    if (element === null) {
      return;
    }
    const distance = element.scrollHeight - element.scrollTop - element.clientHeight;
    if (distance <= BOTTOM_TOLERANCE_PX) {
      following.current = true;
      setAtBottom(true);
    } else if (element.scrollTop < lastTop.current) {
      // Scrolling up is the user leaving the tail. Content growing changes no scroll position.
      following.current = false;
      setAtBottom(false);
    }
    lastTop.current = element.scrollTop;
  }

  function jumpToLatest(): void {
    const element = scroller.current;
    following.current = true;
    setAtBottom(true);
    if (element !== null) {
      element.scrollTop = element.scrollHeight;
    }
  }

  return (
    <div className={styles.wrap}>
      <div ref={scroller} className={styles.scroller} role="region" aria-label={label} tabIndex={0} onScroll={onScroll}>
        <ul className={styles.rows} style={{ height: total }}>
          {items.map((item) => (
            <li
              key={item.key}
              ref={virtualizer.measureElement}
              data-index={item.index}
              className={styles.row}
              style={{ transform: `translateY(${String(item.start)}px)` }}
              aria-posinset={item.index + 1}
              aria-setsize={count}
            >
              {renderRow(item.index)}
            </li>
          ))}
        </ul>
      </div>
      {atBottom || count === 0 ? null : (
        <Button className={styles.jump} variant="secondary" size="sm" icon={<ArrowDownIcon />} onClick={jumpToLatest}>
          {JUMP_TO_LATEST}
        </Button>
      )}
    </div>
  );
}
