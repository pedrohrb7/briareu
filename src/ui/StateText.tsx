import type { WorkerState } from "../bindings/WorkerState";
import { cx } from "./cx";
import { Dot, type DotKind, type NoteTone } from "./Dot";
import { STATE_LABELS } from "./stateLabels";
import styles from "./StateText.module.css";

/** Which color the words take; queued, cancelled and the leader's idle states stay quiet. */
const TONE: Record<WorkerState, string> = {
  queued: "quiet",
  starting: "running",
  running: "running",
  waiting: "info",
  idle: "quiet",
  dormant: "quiet",
  succeeded: "success",
  failed: "danger",
  cancelled: "quiet",
  interrupted: "warning",
};

interface StateTextProps {
  state: WorkerState;
  /** Overrides the words, for a state shown under another name (an orchestration that finished). */
  label?: string;
  className?: string;
}

/** A worker state as a dot plus words (DESIGN_SYSTEM.md, State words and dots). */
export function StateText({ state, label = STATE_LABELS[state], className }: StateTextProps) {
  return (
    <span className={cx(styles.state, styles[TONE[state]], className)}>
      <Dot kind={state} />
      {label}
    </span>
  );
}

/** A note: a dot in a status color plus words in the same color. */
export function NoteText({ tone, children, className }: { tone: NoteTone; children: string; className?: string }) {
  const kind: DotKind = tone;
  return (
    <span className={cx(styles.state, styles[tone], className)}>
      <Dot kind={kind} />
      {children}
    </span>
  );
}

export type StatusTone = "quiet" | "running" | "info" | "success" | "warning" | "danger" | "accent";

/** Any dot with words in a chosen tone: an orchestration's stage, a card's note. */
export function StatusText({
  dot,
  tone,
  children,
  className,
}: {
  dot?: DotKind;
  tone: StatusTone;
  children: string;
  className?: string;
}) {
  return (
    <span className={cx(styles.state, styles[tone], className)}>
      {dot === undefined ? null : <Dot kind={dot} />}
      {children}
    </span>
  );
}
