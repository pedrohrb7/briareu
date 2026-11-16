import { useId, type ChangeEvent, type Ref } from "react";

import { cx } from "./cx";
import styles from "./Checkbox.module.css";

interface CheckboxProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** The words beside the box; they are the control's accessible name. */
  label: string;
  disabled?: boolean;
  className?: string;
  ref?: Ref<HTMLInputElement>;
}

/**
 * A yes or no the user answers deliberately, such as "I checked these files" (DESIGN_SYSTEM.md,
 * Dialogs). A native checkbox in the accent color, so it keeps the platform's keyboard and
 * screen-reader behavior; for a setting that takes effect at once use `Switch`.
 */
export function Checkbox({ checked, onChange, label, disabled, className, ref }: CheckboxProps) {
  const id = useId();
  return (
    <label htmlFor={id} className={cx(styles.row, disabled && styles.disabled, className)}>
      <input
        ref={ref}
        id={id}
        type="checkbox"
        className={styles.box}
        checked={checked}
        disabled={disabled}
        onChange={(event: ChangeEvent<HTMLInputElement>) => {
          onChange(event.target.checked);
        }}
      />
      <span>{label}</span>
    </label>
  );
}
