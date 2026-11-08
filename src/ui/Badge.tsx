import type { ReactNode } from "react";

import { cx } from "./cx";
import styles from "./Badge.module.css";

export type BadgeTone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";

interface BadgeProps {
  tone?: BadgeTone;
  /** A decorative icon before the label; a badge never relies on color alone. */
  icon?: ReactNode;
  /** The label font: `mono` for model names and similar identifiers. */
  font?: "sans" | "mono";
  children: ReactNode;
}

/** A status or neutral badge (DESIGN_SYSTEM.md, Badges). Worker states use `StateBadge`. */
export function Badge({ tone = "neutral", icon, font = "sans", children }: BadgeProps) {
  return (
    <span className={cx(styles.badge, styles[tone], font === "mono" && styles.mono)}>
      {icon}
      {children}
    </span>
  );
}
