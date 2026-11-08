import type { SelectHTMLAttributes } from "react";

import { Field, type FieldProps } from "./Field";
import controls from "./controls.module.css";
import styles from "./Select.module.css";
import { cx } from "./cx";

interface SelectProps
  extends FieldProps, Omit<SelectHTMLAttributes<HTMLSelectElement>, "id" | "aria-invalid" | "aria-describedby"> {
  /** The options; a disabled one stays visible with the reason in its label. */
  options: readonly { value: string; label: string; disabled?: boolean }[];
}

/** A native select drawn as a filled field with a chevron. */
export function Select({ label, labelHidden, hint, error, options, className, ...select }: SelectProps) {
  return (
    <Field label={label} {...(labelHidden === undefined ? {} : { labelHidden })} hint={hint} error={error}>
      {(control) => (
        <select {...select} {...control} className={cx(controls.control, controls.input, styles.select, className)}>
          {options.map((option) => (
            <option key={option.value} value={option.value} disabled={option.disabled === true}>
              {option.label}
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}
