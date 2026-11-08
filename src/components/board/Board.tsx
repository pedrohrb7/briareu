import { useId, type ReactNode } from "react";

import { BOARD_COLUMNS, type BoardColumn, type BoardColumns } from "../../lib/board";
import { formatNumber } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Skeleton } from "../../ui/Skeleton";
import styles from "./Board.module.css";
import { BOARD_EMPTY, BOARD_LABEL, COLUMN_TITLES } from "./messages";
import { WorkerCard } from "./WorkerCard";

interface BoardProps {
  columns: BoardColumns;
  /** The worker whose inspector is open. */
  selectedWorkerId: string | undefined;
  onToggleWorker: (workerId: string) => void;
}

/** The lanes of the orchestration view that hold a worker, cards in task order. */
export function Board({ columns, selectedWorkerId, onToggleWorker }: BoardProps) {
  const shown = BOARD_COLUMNS.filter((column) => columns[column].length > 0);
  if (shown.length === 0) {
    return (
      <p className={styles.empty} role="group" aria-label={BOARD_LABEL}>
        {BOARD_EMPTY}
      </p>
    );
  }
  return (
    <div className={styles.board} role="group" aria-label={BOARD_LABEL}>
      {shown.map((column) => (
        <Lane key={column} column={column}>
          {columns[column].map((worker) => (
            <li key={worker.id}>
              <WorkerCard worker={worker} selected={worker.id === selectedWorkerId} onToggle={onToggleWorker} />
            </li>
          ))}
        </Lane>
      ))}
    </div>
  );
}

function Lane({ column, children }: { column: BoardColumn; children: ReactNode[] }) {
  const titleId = useId();
  return (
    <section className={styles.lane} aria-labelledby={titleId}>
      <h2 id={titleId} className={cx("label", styles.laneTitle)}>
        {COLUMN_TITLES[column]}
        <span className={cx(styles.count, "tabular")}>{formatNumber(children.length)}</span>
      </h2>
      <ul className={styles.cards}>{children}</ul>
    </section>
  );
}

/** The board's shape while the workers load: the lanes that usually hold cards, with placeholders. */
export function BoardSkeleton() {
  return (
    <div className={styles.board} role="group" aria-label={BOARD_LABEL} aria-busy="true">
      {(["queued", "running"] as const).map((column) => (
        <section key={column} className={styles.lane} aria-label={COLUMN_TITLES[column]}>
          <h2 className={cx("label", styles.laneTitle)}>{COLUMN_TITLES[column]}</h2>
          <div className={styles.cards}>
            <Skeleton className={styles.skeletonCard} />
            <Skeleton className={styles.skeletonCard} />
          </div>
        </section>
      ))}
    </div>
  );
}
