import { useId } from "react";

import { formatNumber } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Skeleton } from "../../ui/Skeleton";
import { BoardCard } from "./BoardCard";
import styles from "./Board.module.css";
import type { CardModel } from "./cardModel";
import { BOARD_EMPTY, BOARD_LABEL, COLUMN_TITLES } from "./messages";

export interface Lane {
  id: string;
  title: string;
  cards: CardModel[];
}

interface BoardProps {
  /** The lanes that hold a card, in order. */
  lanes: Lane[];
  /** The worker whose inspector is open. */
  selectedWorkerId: string | undefined;
  onToggleWorker: (workerId: string) => void;
  /** What an empty board says: no workers (manual), no subtasks yet (leader). */
  emptyText?: string;
}

/** The lanes of the orchestration view, only the ones that hold a card, as the prototype draws them. */
export function Board({ lanes, selectedWorkerId, onToggleWorker, emptyText = BOARD_EMPTY }: BoardProps) {
  if (lanes.length === 0) {
    return (
      <p className={styles.empty} role="group" aria-label={BOARD_LABEL}>
        {emptyText}
      </p>
    );
  }
  return (
    <div className={styles.board} role="group" aria-label={BOARD_LABEL}>
      {lanes.map((lane) => (
        <LaneView key={lane.id} lane={lane} selectedWorkerId={selectedWorkerId} onToggleWorker={onToggleWorker} />
      ))}
    </div>
  );
}

function LaneView({ lane, selectedWorkerId, onToggleWorker }: { lane: Lane } & Omit<BoardProps, "lanes" | "emptyText">) {
  const titleId = useId();
  return (
    <section className={styles.lane} aria-labelledby={titleId}>
      <h2 id={titleId} className={cx("label", styles.laneTitle)}>
        {lane.title} <span className={cx(styles.count, "tabular")}>{formatNumber(lane.cards.length)}</span>
      </h2>
      <ul className={styles.cards}>
        {lane.cards.map((card) => (
          <li key={card.key}>
            <BoardCard card={card} selected={card.workerId !== null && card.workerId === selectedWorkerId} onToggle={onToggleWorker} />
          </li>
        ))}
      </ul>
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
