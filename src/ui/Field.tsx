import { useId, type ReactNode } from "react";

import { AlertIcon } from "./icons";
import styles from "./Field.module.css";

export interface FieldProps {
  label: string;
  /** The label stays for assistive technology but is not drawn, for a field whose row already says what it is. */
  labelHidden?: boolean;
  /** Helper text under the field. */
  hint?: ReactNode;
  /** The validation message; the field is invalid while it is set. */
  error?: string | undefined;
}

interface FieldFrameProps extends FieldProps {
  /** Receives the props to spread on the control, so the label and messages stay linked to it. */
  children: (control: ControlProps) => ReactNode;
}

export interface ControlProps {
  id: string;
  "aria-invalid": true | undefined;
  "aria-describedby": string | undefined;
}

/** Label above a control, with helper text and an error message below, linked for assistive tech. */
export function Field({ label, labelHidden = false, hint, error, children }: FieldFrameProps) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy = [hint === undefined ? null : hintId, error === undefined ? null : errorId]
    .filter((part) => part !== null)
    .join(" ");
  return (
    <div className={styles.field}>
      <label className={labelHidden ? "visually-hidden" : styles.label} htmlFor={id}>
        {label}
      </label>
      {children({
        id,
        "aria-invalid": error === undefined ? undefined : true,
        "aria-describedby": describedBy === "" ? undefined : describedBy,
      })}
      {hint === undefined ? null : (
        <p id={hintId} className={styles.hint}>
          {hint}
        </p>
      )}
      {error === undefined ? null : <FieldError id={errorId}>{error}</FieldError>}
    </div>
  );
}

/** An inline error: icon plus words, never color alone. */
export function FieldError({ id, children }: { id?: string; children: ReactNode }) {
  return (
    <p id={id} className={styles.error}>
      <AlertIcon />
      <span>{children}</span>
    </p>
  );
}
