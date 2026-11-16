import type { Ref } from "react";

import type { Identity, IdentityErrors } from "../../lib/firstCommit";
import { TextField } from "../../ui/TextField";
import type { IdentityField } from "./firstCommitModel";
import styles from "./IdentityFields.module.css";
import * as t from "./messages";

interface IdentityFieldsProps {
  identity: Identity;
  /** The errors that show now (after a blur or an attempt). */
  errors: IdentityErrors;
  onChange: (field: IdentityField, value: string) => void;
  onBlur: (field: IdentityField) => void;
  /** Enter in a field only shows the errors: it never confirms (rule 72). */
  onEnter: () => void;
  /** The element that holds both inputs, so the dialog can focus the first empty one. */
  ref?: Ref<HTMLDivElement>;
}

/** Name and Email side by side, with the note that they are used for this commit only (rule 70). */
export function IdentityFields({ identity, errors, onChange, onBlur, onEnter, ref }: IdentityFieldsProps) {
  const input = (field: IdentityField, label: string, messages: Record<string, string>) => {
    const kind = errors[field];
    return (
      <TextField
        label={label}
        name={field}
        value={identity[field]}
        error={kind === null ? undefined : messages[kind]}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => {
          onChange(field, event.target.value);
        }}
        onBlur={() => {
          onBlur(field);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            onEnter();
          }
        }}
      />
    );
  };
  return (
    <div className={styles.block}>
      <div ref={ref} className={styles.fields}>
        {input("name", t.NAME, t.NAME_ERRORS)}
        {input("email", t.EMAIL, t.EMAIL_ERRORS)}
      </div>
      <p className={styles.note}>{t.IDENTITY_NOTE}</p>
    </div>
  );
}
