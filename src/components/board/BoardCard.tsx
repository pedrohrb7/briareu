import { memo, type CSSProperties } from "react";

import type { WorkerView } from "../../bindings/WorkerView";
import { useNow } from "../../hooks/useNow";
import { isTicking } from "../../lib/board";
import { formatCostShort, formatElapsed, modelFamily } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { BYPASS_LABEL } from "../worker/messages";
import styles from "./BoardCard.module.css";
import type { CardModel, CardNote } from "./cardModel";
import { CARD_COST_ESTIMATE, COST_LABEL, ELAPSED_LABEL, NO_ELAPSED } from "./messages";

/** A time or cost with the word that names it for assistive technology, which the eye does not need. */
function Fact({ text, label }: { text: string; label: string }) {
  return (
    <span>
      <span className="visually-hidden">{label}</span> {text}
    </span>
  );
}

function TickingElapsed({ startedAt }: { startedAt: number }) {
  const now = useNow();
  return <Fact text={formatElapsed(startedAt, null, now)} label={ELAPSED_LABEL} />;
}

/** Whether the card has a time and a cost to give: the worker's process ran. */
const ran = (worker: WorkerView | null): worker is WorkerView => worker !== null && worker.started_at !== null;

/**
 * Time and cost of a worker that ran. The elapsed time ticks only while its process is up; a worker
 * that stopped without an end (interrupted) has none to give, so a dash. A cost that is not final
 * carries a tooltip that says so, not a visible mark.
 */
function Numbers({ worker }: { worker: WorkerView }) {
  const { started_at: startedAt, ended_at: endedAt } = worker;
  if (startedAt === null) {
    return null;
  }
  const elapsed = isTicking(worker.state) ? (
    <TickingElapsed startedAt={startedAt} />
  ) : (
    <Fact text={endedAt === null ? NO_ELAPSED : formatElapsed(startedAt, endedAt, 0)} label={ELAPSED_LABEL} />
  );
  const cost = formatCostShort(worker.cost_usd);
  return (
    <>
      <span aria-hidden="true">&middot;</span>
      {elapsed}
      <span aria-hidden="true">&middot;</span>
      <span {...(worker.cost_final ? {} : { title: CARD_COST_ESTIMATE })}>
        <Fact text={cost} label={COST_LABEL} />
      </span>
    </>
  );
}

function Note({ note }: { note: CardNote }) {
  return (
    <span className={cx(styles.note, styles[note.tone])}>
      <span
        className={cx(styles.words, note.style === "step" && "mono")}
        title={note.style === "words" ? undefined : note.text}
      >
        {note.text}
      </span>
      {note.extra === null ? null : <span className={cx(styles.extra, note.extraMono === true && "mono")}>{note.extra}</span>}
    </span>
  );
}

interface BoardCardProps {
  card: CardModel;
  /** The inspector is open for this card's worker. */
  selected: boolean;
  onToggle: (workerId: string) => void;
  /** `node` draws it as a node of the delegation graph (running.html), placed by `style`. */
  variant?: "card" | "node";
  style?: CSSProperties;
}

/**
 * One card as the prototype draws it: dot, title and ref; model, time and cost; state words or the
 * last step. A button that opens the inspector once the subtask has a worker; before that it is
 * plain text (there is nothing to inspect).
 */
export const BoardCard = memo(function BoardCard({ card, selected, onToggle, variant = "card", style }: BoardCardProps) {
  const { worker, workerId } = card;
  const body = (
    <>
      <span className={styles.top}>
        <Dot kind={card.dot} />
        <span className={styles.title} title={card.title}>
          {card.title}
        </span>
        {card.ref === "" ? null : <span className={cx("mono", styles.ref)}>{card.ref}</span>}
      </span>
      {card.model === null && !ran(worker) ? null : (
        <span className={cx(styles.facts, "tabular")}>
          {card.model === null ? null : <span className="mono">{modelFamily(card.model)}</span>}
          {ran(worker) ? <Numbers worker={worker} /> : null}
        </span>
      )}
      <Note note={card.note} />
      {card.bypass ? (
        <span className={cx(styles.note, styles.warning)}>
          <Dot kind="warning" />
          <span className={styles.words}>{BYPASS_LABEL}</span>
        </span>
      ) : null}
    </>
  );
  const classes = cx(
    styles.card,
    variant === "node" && styles.node,
    card.dimmed && (variant === "node" ? styles.dimmedNode : styles.dimmed),
    selected && styles.selected,
  );
  if (workerId === null) {
    return (
      <div className={classes} style={style}>
        {body}
      </div>
    );
  }
  return (
    <button
      type="button"
      className={classes}
      style={style}
      data-worker-id={workerId}
      aria-pressed={selected}
      aria-label={card.label}
      onClick={() => {
        onToggle(workerId);
      }}
    >
      {body}
    </button>
  );
});
