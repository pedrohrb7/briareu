import { useState } from "react";

import { Button } from "../../ui/Button";
import { FieldError } from "../../ui/Field";
import { CloseIcon, PlusIcon } from "../../ui/icons";
import { TextField } from "../../ui/TextField";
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

/** Rule 9a: command prefixes workers may run without asking, each added or removed as a unit. */
export function AllowlistEditor({ commands, check, errorFor, onAdd, onRemove }: AllowlistEditorProps) {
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

  return (
    <div className={styles.editor}>
      <TextField
        label="Allowed command"
        font="mono"
        value={draft}
        placeholder="npm test"
        spellCheck={false}
        autoComplete="off"
        hint="Workers may run commands that start with an entry without asking. Read-only commands such as git status need none."
        error={problem}
        onChange={(event) => {
          setDraft(event.target.value);
          setProblem(undefined);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            add();
          }
        }}
        trailing={
          <Button variant="secondary" icon={<PlusIcon />} onClick={add}>
            Add
          </Button>
        }
      />
      {commands.length === 0 ? (
        <p className={styles.empty}>No commands allowed yet.</p>
      ) : (
        <ul className={styles.list} aria-label="Allowed commands">
          {commands.map((command, index) => {
            const error = errorFor(index);
            return (
              <li key={command} className={styles.entry}>
                <div className={styles.row}>
                  <code className={styles.command} title={command}>
                    {command}
                  </code>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Remove ${command}`}
                    icon={<CloseIcon />}
                    onClick={() => {
                      onRemove(index);
                    }}
                  />
                </div>
                {error === undefined ? null : <FieldError>{error}</FieldError>}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
