import { useState, type ReactNode } from "react";

import type { RepoPreflight } from "../../bindings/RepoPreflight";
import type { Preflight } from "../../hooks/useRepositoryPreflight";
import { formatNumber, shortSha } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Dot } from "../../ui/Dot";
import { TextField } from "../../ui/TextField";
import { cx } from "../../ui/cx";
import { describeRefusal } from "./messages";
import styles from "./RepositoryField.module.css";

interface RepositoryFieldProps {
  /** `leader` has a Browse button and a line saying what the check found; `manual` is the bare field. */
  variant: "leader" | "manual";
  value: string;
  onChange: (value: string) => void;
  onBlur: () => void;
  /** Opens the folder picker; resolves when it closed. */
  onBrowse: () => Promise<void>;
  preflight: Preflight;
  /** A message about the value itself (empty, or the core's refusal of the last submit). */
  error: string | undefined;
}

/** The repository path and, in the leader form, a Browse button and the result of its check (rules 2 and 4). */
export function RepositoryField({ variant, value, onChange, onBlur, onBrowse, preflight, error }: RepositoryFieldProps) {
  const [browsing, setBrowsing] = useState(false);
  const refusal = preflight.status === "refused" ? describeRefusal(preflight.error) : undefined;
  const found = variant === "leader" ? foundLine(preflight) : undefined;

  return (
    <TextField
      label="Repository"
      font="mono"
      value={value}
      placeholder="/home/you/projects/app"
      spellCheck={false}
      autoComplete="off"
      note={error === undefined && refusal === undefined ? found : undefined}
      error={error ?? refusal}
      onChange={(event) => {
        onChange(event.target.value);
      }}
      onBlur={onBlur}
      trailing={
        variant === "leader" ? (
          <Button
            pending={browsing}
            onClick={() => {
              setBrowsing(true);
              void onBrowse().finally(() => {
                setBrowsing(false);
              });
            }}
          >
            Browse
          </Button>
        ) : undefined
      }
    />
  );
}

/** One quiet line under the field: the branch and whether the working tree is clean. */
function foundLine(preflight: Preflight): ReactNode {
  if (preflight.status === "checking") {
    return <span className={styles.status}>Checking the repository...</span>;
  }
  if (preflight.status !== "ok") {
    return undefined;
  }
  const { repository } = preflight;
  const dirty = repository.dirty_count > 0;
  return (
    <span className={cx(styles.status, dirty ? styles.warn : styles.ok)} role="status">
      <Dot kind={dirty ? "warning" : "success"} />
      {describeFound(repository)}
    </span>
  );
}

function describeFound(repository: RepoPreflight): string {
  const place =
    repository.head_ref === null ? `detached at ${shortSha(repository.head_commit)}` : repository.head_ref;
  if (repository.dirty_count === 0) {
    return `${place}, clean working tree`;
  }
  return repository.dirty_count === 1
    ? `${place}, 1 uncommitted change`
    : `${place}, ${formatNumber(repository.dirty_count)} uncommitted changes`;
}
