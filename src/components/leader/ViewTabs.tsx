import { cx } from "../../ui/cx";
import styles from "./ViewTabs.module.css";
import { GRAPH_UNAVAILABLE, VIEW_ACTIVITY, VIEW_BOARD, VIEW_GRAPH, VIEWS_LABEL } from "./messages";
import { useId } from "react";

export type LeaderView = "board" | "activity";

interface ViewTabsProps {
  value: LeaderView;
  onChange: (view: LeaderView) => void;
}

/**
 * Graph, Board and Activity as text tabs. The graph comes in a later step: its tab is there as
 * drawn but disabled, with the reason for assistive technology.
 */
export function ViewTabs({ value, onChange }: ViewTabsProps) {
  const reasonId = useId();
  return (
    <nav className={styles.views} aria-label={VIEWS_LABEL}>
      <button type="button" className={cx(styles.view, styles.disabled)} aria-disabled="true" aria-describedby={reasonId}>
        {VIEW_GRAPH}
      </button>
      <span id={reasonId} className="visually-hidden">
        {GRAPH_UNAVAILABLE}
      </span>
      <button
        type="button"
        className={styles.view}
        aria-current={value === "board" ? "page" : undefined}
        onClick={() => {
          onChange("board");
        }}
      >
        {VIEW_BOARD}
      </button>
      <button
        type="button"
        className={styles.view}
        aria-current={value === "activity" ? "page" : undefined}
        onClick={() => {
          onChange("activity");
        }}
      >
        {VIEW_ACTIVITY}
      </button>
    </nav>
  );
}
