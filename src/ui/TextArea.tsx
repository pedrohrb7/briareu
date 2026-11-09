import type { TextareaHTMLAttributes } from "react";

import { cx } from "./cx";
import { Field, type FieldProps } from "./Field";
import styles from "./controls.module.css";

interface TextAreaProps
  extends FieldProps, Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, "id" | "aria-invalid" | "aria-describedby"> {
  /** `large` for prose the user reads back, such as the goal. */
  font?: "sans" | "mono" | "large";
  /** `inset` for a field on a raised surface: the page's tone with a hairline. */
  tone?: "filled" | "inset";
}

export function TextArea({
  label,
  labelHidden,
  hint,
  error,
  font = "sans",
  tone = "filled",
  className,
  rows = 3,
  ...input
}: TextAreaProps) {
  return (
    <Field label={label} {...(labelHidden === undefined ? {} : { labelHidden })} hint={hint} error={error}>
      {(control) => (
        <textarea
          {...input}
          {...control}
          rows={rows}
          className={cx(styles.control, styles.textarea, tone === "inset" && styles.inset, font === "mono" && styles.mono, font === "large" && styles.large, className)}
        />
      )}
    </Field>
  );
}
