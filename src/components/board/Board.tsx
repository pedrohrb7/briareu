import { useId, type ReactNode } from "react";

import { BOARD_COLUMNS, type BoardColumn, type BoardColumns } from "../../lib/board";
import { formatNumber } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Skeleton } from "../../ui/Skeleton";
import styles from "./Board.module.css";
import { BOARD_LABEL, COLUMN_EMPTY, COLUMN_TITLES } from "./messages";
import { WorkerCard } from "./WorkerCard";

interface BoardProps {
  columns: BoardColumns;
  /** The worker whose panel is open. */
  selectedWorkerId: string | undefined;
  onToggleWorker: (workerId: string) => void;
}

/** The five columns of the orchestration view, cards in task order. */
export function Board({ columns, selectedWorkerId, onToggleWorker }: BoardProps) {
  return (
    <div className={styles.board} role="group" aria-label={BOARD_LABEL}>
      {BOARD_COLUMNS.map((column) => (
        <Column key={column} column={column}>
          {columns[column].map((worker) => (
            <li key={worker.id}>
              <WorkerCard worker={worker} selected={worker.id === selectedWorkerId} onToggle={onToggleWorker} />
            </li>
          ))}
        </Column>
      ))}
    </div>
  );
}

function Column({ column, children }: { column: BoardColumn; children: ReactNode[] }) {
  const titleId = useId();
  return (
    <section className={styles.column} aria-labelledby={titleId}>
      <h2 id={titleId} className={styles.columnTitle}>
        {COLUMN_TITLES[column]}
        <span className={cx(styles.count, "tabular")}>{formatNumber(children.length)}</span>
      </h2>
      {children.length > 0 ? (
        <ul className={styles.cards}>{children}</ul>
      ) : (
        <p className={styles.empty}>{COLUMN_EMPTY[column]}</p>
      )}
    </section>
  );
}

/** The board's shape while the workers load: the columns with a few placeholder cards. */
export function BoardSkeleton() {
  return (
    <div className={styles.board} role="group" aria-label={BOARD_LABEL} aria-busy="true">
      {BOARD_COLUMNS.map((column) => (
        <section key={column} className={styles.column} aria-label={COLUMN_TITLES[column]}>
          <h2 className={styles.columnTitle}>{COLUMN_TITLES[column]}</h2>
          <div className={styles.cards}>
            {column === "running" || column === "queued" ? (
              <>
                <Skeleton className={styles.skeletonCard} />
                <Skeleton className={styles.skeletonCard} />
              </>
            ) : null}
          </div>
        </section>
      ))}
    </div>
  );
}
