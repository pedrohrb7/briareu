import type { InputHTMLAttributes, ReactNode } from "react";

import { cx } from "./cx";
import { Field, type FieldProps } from "./Field";
import styles from "./controls.module.css";
import rowStyles from "./TextField.module.css";

interface TextFieldProps
  extends FieldProps, Omit<InputHTMLAttributes<HTMLInputElement>, "id" | "aria-invalid" | "aria-describedby"> {
  /** `mono` for paths, branches and commands; `numeric` for a number drawn as text. */
  font?: "sans" | "mono" | "numeric";
  /** A control beside the input, such as a Browse button. */
  trailing?: ReactNode;
}

export function TextField({
  label,
  labelHidden,
  hint,
  note,
  error,
  font = "sans",
  trailing,
  className,
  ...input
}: TextFieldProps) {
  return (
    <Field label={label} {...(labelHidden === undefined ? {} : { labelHidden })} hint={hint} note={note} error={error}>
      {(control) => {
        const field = (
          <input
            {...input}
            {...control}
            className={cx(styles.control, styles.input, font === "mono" && styles.mono, font === "numeric" && styles.numeric, className)}
          />
        );
        return trailing === undefined ? (
          field
        ) : (
          <div className={rowStyles.row}>
            {field}
            {trailing}
          </div>
        );
      }}
    </Field>
  );
}
