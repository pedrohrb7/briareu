import type { ReactNode } from "react";

import { cx } from "../../ui/cx";
import styles from "./ViewTabs.module.css";
import { VIEW_ACTIVITY, VIEW_BOARD, VIEW_GRAPH, VIEWS_LABEL } from "./messages";

export type LeaderView = "graph" | "board" | "activity";

interface ViewTabsProps {
  value: LeaderView;
  onChange: (view: LeaderView) => void;
  /** At the end of the row: the graph's counts, or "Back to the result" of a completed orchestration. */
  trailing?: ReactNode;
}

const VIEWS: { id: LeaderView; label: string }[] = [
  { id: "graph", label: VIEW_GRAPH },
  { id: "board", label: VIEW_BOARD },
  { id: "activity", label: VIEW_ACTIVITY },
];

/** Graph, Board and Activity as text tabs, as running.html draws them. */
export function ViewTabs({ value, onChange, trailing }: ViewTabsProps) {
  return (
    <nav className={styles.views} aria-label={VIEWS_LABEL}>
      {VIEWS.map((view) => (
        <button
          key={view.id}
          type="button"
          className={cx(styles.view)}
          aria-current={value === view.id ? "page" : undefined}
          onClick={() => {
            onChange(view.id);
          }}
        >
          {view.label}
        </button>
      ))}
      {trailing === undefined ? null : <span className={styles.trailing}>{trailing}</span>}
    </nav>
  );
}
