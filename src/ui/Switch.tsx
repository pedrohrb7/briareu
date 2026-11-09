import { useId, type ChangeEvent, type ReactNode } from "react";

import { cx } from "./cx";
import styles from "./Switch.module.css";

interface SwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  hint?: ReactNode;
  /** `center` aligns the track with the label and hint; `top` with the label's first line. */
  align?: "center" | "top";
  disabled?: boolean;
  className?: string;
}

/** A boolean setting: a checkbox exposed as a switch, its hint linked as the description. */
export function Switch({ checked, onChange, label, hint, align = "center", disabled, className }: SwitchProps) {
  const id = useId();
  return (
    <label className={cx(styles.row, align === "top" && styles.top, className)}>
      <input
        type="checkbox"
        role="switch"
        className={styles.switch}
        checked={checked}
        disabled={disabled}
        aria-labelledby={`${id}-label`}
        aria-describedby={hint === undefined ? undefined : `${id}-hint`}
        onChange={(event: ChangeEvent<HTMLInputElement>) => {
          onChange(event.target.checked);
        }}
      />
      <span className={styles.text}>
        <span id={`${id}-label`}>{label}</span>
        {hint === undefined ? null : (
          <span id={`${id}-hint`} className={styles.hint}>
            {hint}
          </span>
        )}
      </span>
    </label>
  );
}
