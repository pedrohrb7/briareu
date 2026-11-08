import type { WorkerState } from "../bindings/WorkerState";
import { cx } from "./cx";
import styles from "./Dot.module.css";

/** The tones a note can use besides a worker state: a dot in a status color, always beside words. */
export type NoteTone = "success" | "warning" | "danger" | "info" | "accent";

export type DotKind = WorkerState | NoteTone;

/**
 * Leader-only states have no screen yet (phase 2a, steps 18 to 21): an idle leader looks queued
 * and a dormant one cancelled. The words beside the dot still say which one it is.
 */
const SHAPE: Record<DotKind, string> = {
  queued: "queued",
  starting: "starting",
  running: "running",
  waiting: "waiting",
  idle: "queued",
  dormant: "cancelled",
  succeeded: "succeeded",
  failed: "failed",
  cancelled: "cancelled",
  interrupted: "interrupted",
  success: "success",
  warning: "warning",
  danger: "danger",
  info: "info",
  accent: "accent",
};

/**
 * A state dot (DESIGN_SYSTEM.md, State words and dots). Its shape differs per state, so it reads
 * without color; it is decorative and always sits beside words.
 */
export function Dot({ kind, className }: { kind: DotKind; className?: string }) {
  return <span className={cx(styles.dot, styles[SHAPE[kind]], className)} aria-hidden="true" />;
}
