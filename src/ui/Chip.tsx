import type { ReactNode } from "react";

import { cx } from "./cx";
import styles from "./Chip.module.css";

interface ChipProps {
  /** `mono` for model names, commands and branches. */
  font?: "sans" | "mono";
  className?: string;
  children: ReactNode;
}

/** A neutral chip states a fact (a model, a provider, a command); a state or a problem uses `NoteText`. */
export function Chip({ font = "sans", className, children }: ChipProps) {
  return <span className={cx(styles.chip, font === "mono" && styles.mono, className)}>{children}</span>;
}
