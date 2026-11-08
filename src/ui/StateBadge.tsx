import type { WorkerState } from "../bindings/WorkerState";
import { cx } from "./cx";
import { STATE_LABELS } from "./stateLabels";
import styles from "./StateBadge.module.css";

/**
 * The leader states have no design tokens yet (phase 2a, step 18): until then a worker blocked in a
 * question and an idle leader look like running, and a dormant leader like interrupted. The label
 * still says which one it is.
 */
type VisualState = Exclude<WorkerState, "waiting" | "idle" | "dormant">;

const VISUAL_STATE: Record<WorkerState, VisualState> = {
  queued: "queued",
  starting: "starting",
  running: "running",
  waiting: "running",
  idle: "running",
  dormant: "interrupted",
  succeeded: "succeeded",
  failed: "failed",
  cancelled: "cancelled",
  interrupted: "interrupted",
};

/** One shape per state, so the badge reads without color (DESIGN_SYSTEM.md, Worker states). */
function Glyph({ state }: { state: VisualState }) {
  switch (state) {
    case "queued":
      return <circle className={styles.stroke} cx="8" cy="8" r="3.5" />;
    case "starting":
      return (
        <>
          <circle className={cx(styles.stroke, styles.faint)} cx="8" cy="8" r="3.5" />
          <path className={cx(styles.stroke, styles.arc)} d="M8 4.5a3.5 3.5 0 0 1 3.5 3.5" />
        </>
      );
    case "running":
      return <circle className={cx(styles.fill, styles.pulse)} cx="8" cy="8" r="4" />;
    case "succeeded":
      return <path className={styles.stroke} d="M4.5 8.5l2.5 2.5 4.5-5.5" />;
    case "failed":
      return <path className={styles.stroke} d="M5 5l6 6M11 5l-6 6" />;
    case "cancelled":
      return <rect className={styles.fill} x="5" y="5" width="6" height="6" rx="1" />;
    case "interrupted":
      return <path className={styles.stroke} d="M6 5v6M10 5v6" />;
  }
}

interface StateBadgeProps {
  state: WorkerState;
  /** Overrides the label, for a state shown under another name (an orchestration that is running). */
  label?: string;
}

export function StateBadge({ state, label = STATE_LABELS[state] }: StateBadgeProps) {
  const visual = VISUAL_STATE[state];
  return (
    <span className={cx(styles.badge, styles[visual])}>
      <svg className={styles.glyph} viewBox="0 0 16 16" aria-hidden="true" focusable="false">
        <Glyph state={visual} />
      </svg>
      {label}
    </span>
  );
}
