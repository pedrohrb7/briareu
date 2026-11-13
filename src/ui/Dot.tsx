import type { WorkerState } from "../bindings/WorkerState";
import { cx } from "./cx";
import styles from "./Dot.module.css";

/** The tones a note can use besides a worker state: a dot in a status color, always beside words. */
export type NoteTone = "success" | "warning" | "danger" | "info" | "accent";

export type DotKind = WorkerState | NoteTone;

/**
 * The prototype's dots: running (solid, with a halo), waiting (a thick info ring), ok (solid), fail
 * (a diamond), interrupted (two bars), cancelled (a filled square), warn, idle (a thin ring) and accent;
 * a paused leader is an idle ring with a dashed edge. Succeeded, failed, interrupted and cancelled differ
 * in shape, not only in color; queued keeps the idle ring.
 */
const SHAPE = {
  queued: "idle",
  starting: "run",
  running: "run",
  waiting: "wait",
  idle: "idle",
  dormant: "dormant",
  succeeded: "ok",
  failed: "fail",
  cancelled: "square",
  interrupted: "bars",
  success: "ok",
  warning: "warn",
  danger: "fail",
  info: "wait",
  accent: "accent",
} as const satisfies Record<DotKind, string>;

type Shape = (typeof SHAPE)[DotKind];

/** The shapes that carry meaning beyond color, exposed as `data-shape`. */
const DATA_SHAPE: Partial<Record<Shape, string>> = { ok: "solid", fail: "diamond", bars: "bars", square: "square" };

/** A state dot (DESIGN_SYSTEM.md, State words and dots). Decorative: it always sits beside words. */
export function Dot({ kind, className }: { kind: DotKind; className?: string }) {
  const shape = SHAPE[kind];
  return <span className={cx(styles.dot, styles[shape], className)} data-shape={DATA_SHAPE[shape]} aria-hidden="true" />;
}
