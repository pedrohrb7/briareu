import { useId, type ReactNode } from "react";

import { AlertIcon } from "./icons";
import styles from "./Field.module.css";

export interface FieldProps {
  label: string;
  /** The label stays for assistive technology but is not drawn, for a field whose row already says what it is. */
  labelHidden?: boolean;
  /** Helper text under the field. */
  hint?: ReactNode;
  /** A line under the field that brings its own look (a result of checking the value), outside the hint's paragraph. */
  note?: ReactNode;
  /** Ids of elements elsewhere on the page that also describe the control (after the hint, before the error). */
  describedBy?: string | undefined;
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
export function Field({ label, labelHidden = false, hint, note, describedBy: extraIds, error, children }: FieldFrameProps) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy = [hint === undefined ? null : hintId, extraIds ?? null, error === undefined ? null : errorId]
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
      {note}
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

/** A labelled group of controls that has no single input for the label to point at. */
export function FieldGroup({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  return (
    <div className={styles.field} role="group" aria-labelledby={id}>
      <span id={id} className={styles.label}>
        {label}
      </span>
      {children}
    </div>
  );
}
