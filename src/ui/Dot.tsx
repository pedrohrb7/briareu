import type { WorkerState } from "../bindings/WorkerState";
import { cx } from "./cx";
import styles from "./Dot.module.css";

/** The tones a note can use besides a worker state: a dot in a status color, always beside words. */
export type NoteTone = "success" | "warning" | "danger" | "info" | "accent";

export type DotKind = WorkerState | NoteTone;

/**
 * The prototype's seven dots: running (solid, with a halo), waiting (a thick info ring), ok, fail,
 * warn, idle (a thin ring) and accent; a paused leader is an idle ring with a dashed edge.
 */
const SHAPE: Record<DotKind, string> = {
  queued: "idle",
  starting: "run",
  running: "run",
  waiting: "wait",
  idle: "idle",
  dormant: "dormant",
  succeeded: "ok",
  failed: "fail",
  cancelled: "idle",
  interrupted: "warn",
  success: "ok",
  warning: "warn",
  danger: "fail",
  info: "wait",
  accent: "accent",
};

/** A state dot (DESIGN_SYSTEM.md, State words and dots). Decorative: it always sits beside words. */
export function Dot({ kind, className }: { kind: DotKind; className?: string }) {
  return <span className={cx(styles.dot, styles[SHAPE[kind]], className)} aria-hidden="true" />;
}
