import { useState } from "react";

import { FieldError, FieldGroup } from "../../ui/Field";
import { CloseIcon } from "../../ui/icons";
import { LinkButton } from "../../ui/LinkButton";
import { cx } from "../../ui/cx";
import styles from "./AllowlistEditor.module.css";

interface AllowlistEditorProps {
  commands: readonly string[];
  /** Why `candidate` cannot join the list, or undefined when it can. */
  check: (candidate: string) => string | undefined;
  /** The message to show for the entry at `index` (the core's, after a submit). */
  errorFor: (index: number) => string | undefined;
  onAdd: (command: string) => void;
  onRemove: (index: number) => void;
}

/**
 * Rule 9a: command prefixes workers may run without asking, drawn as chips with "+ Add" after
 * them. "+ Add" opens a small field in the row (Enter adds, Escape closes); a chip shows its
 * remove button on hover and focus.
 */
export function AllowlistEditor({ commands, check, errorFor, onAdd, onRemove }: AllowlistEditorProps) {
  const [adding, setAdding] = useState(false);
  const [draft, setDraft] = useState("");
  const [problem, setProblem] = useState<string | undefined>(undefined);

  function add(): void {
    const candidate = draft.trim();
    if (candidate === "") {
      setProblem("Type a command first, for example npm test.");
      return;
    }
    const reason = check(candidate);
    if (reason !== undefined) {
      setProblem(reason);
      return;
    }
    onAdd(candidate);
    setDraft("");
    setProblem(undefined);
  }

  function close(): void {
    setAdding(false);
    setDraft("");
    setProblem(undefined);
  }

  const entryErrors = commands.flatMap((_, index) => errorFor(index) ?? []);

  return (
    <FieldGroup label="Commands workers may run">
      <div className={styles.list}>
        {commands.map((command, index) => (
          <span
            key={command}
            className={cx(styles.chip, errorFor(index) !== undefined && styles.invalid)}
            title={command}
          >
            <span className={styles.command}>{command}</span>
            <button
              type="button"
              className={styles.remove}
              aria-label={`Remove ${command}`}
              onClick={() => {
                onRemove(index);
              }}
            >
              <CloseIcon />
            </button>
          </span>
        ))}
        {adding ? (
          <input
            className={styles.draft}
            aria-label="New command"
            aria-invalid={problem === undefined ? undefined : true}
            value={draft}
            placeholder="npm test"
            spellCheck={false}
            autoComplete="off"
            autoFocus
            onChange={(event) => {
              setDraft(event.target.value);
              setProblem(undefined);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                add();
              } else if (event.key === "Escape") {
                event.preventDefault();
                close();
              }
            }}
            onBlur={() => {
              if (draft.trim() === "") {
                close();
              }
            }}
          />
        ) : (
          <LinkButton
            onClick={() => {
              setAdding(true);
            }}
          >
            + Add
          </LinkButton>
        )}
      </div>
      {problem === undefined && entryErrors.length === 0 ? null : (
        <div className={styles.errors}>
          {problem === undefined ? null : <FieldError>{problem}</FieldError>}
          {entryErrors.map((message) => (
            <FieldError key={message}>{message}</FieldError>
          ))}
        </div>
      )}
    </FieldGroup>
  );
}
