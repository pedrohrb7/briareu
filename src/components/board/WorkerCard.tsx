import { memo, useId } from "react";

import type { WorkerView } from "../../bindings/WorkerView";
import { isTicking, neverStarted } from "../../lib/board";
import { formatLastStep, formatPlural } from "../../lib/format";
import { Badge } from "../../ui/Badge";
import { cx } from "../../ui/cx";
import { AlertIcon } from "../../ui/icons";
import { STATE_LABELS } from "../../ui/stateLabels";
import { StateBadge } from "../../ui/StateBadge";
import {
  BYPASS_LABEL,
  DEFAULT_MODEL_LABEL,
  FAILURE_TEXT,
  interruptedText,
  providerLabel,
} from "../worker/messages";
import { WorkerNumbers } from "../worker/WorkerNumbers";
import { DENIALS, NO_STEP_YET } from "./messages";
import styles from "./WorkerCard.module.css";

interface WorkerCardProps {
  worker: WorkerView;
  /** The worker panel is open for this worker. */
  selected: boolean;
  /** Opens the panel, or closes it when this worker's is the one open. */
  onToggle: (workerId: string) => void;
}

/** Rule 12 and rule 9: one worker on the board. A button that opens its panel. */
export const WorkerCard = memo(function WorkerCard({ worker, selected, onToggle }: WorkerCardProps) {
  const detailsId = useId();
  const step = formatLastStep(worker.last_step);
  const denials = worker.denials.length;
  const failure = worker.state === "failed" && worker.failure !== null ? FAILURE_TEXT[worker.failure.reason] : null;

  return (
    <button
      type="button"
      className={cx(styles.card, selected && styles.selected)}
      data-worker-id={worker.id}
      aria-pressed={selected}
      aria-label={`${worker.title}, ${STATE_LABELS[worker.state]}`}
      aria-describedby={detailsId}
      onClick={() => {
        onToggle(worker.id);
      }}
    >
      <span className={styles.title} title={worker.title}>
        {worker.title}
      </span>
      <span className={styles.badges}>
        <StateBadge state={worker.state} />
        <Badge>{providerLabel(worker.provider)}</Badge>
        {worker.model === null ? <Badge>{DEFAULT_MODEL_LABEL}</Badge> : <Badge font="mono">{worker.model}</Badge>}
      </span>
      <span id={detailsId} className={styles.details}>
        <WorkerNumbers worker={worker} stacked />
        {step !== "" ? (
          <span className={styles.step} title={step}>
            {step}
          </span>
        ) : isTicking(worker.state) ? (
          <span className={cx(styles.step, styles.muted)}>{NO_STEP_YET}</span>
        ) : null}
        {failure === null ? null : <span className={styles.failure}>{failure}</span>}
        {worker.state === "interrupted" ? <span className={styles.note}>{interruptedText(neverStarted(worker))}</span> : null}
        {denials > 0 || worker.bypass_permissions ? (
          <span className={styles.flags}>
            {denials > 0 ? (
              <Badge tone="warning" icon={<AlertIcon />}>
                {formatPlural(denials, DENIALS)}
              </Badge>
            ) : null}
            {worker.bypass_permissions ? (
              <Badge tone="warning" icon={<AlertIcon />}>
                {BYPASS_LABEL}
              </Badge>
            ) : null}
          </span>
        ) : null}
      </span>
    </button>
  );
});
