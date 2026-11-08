import { useState } from "react";

import type { Preflight } from "../../hooks/useRepositoryPreflight";
import { describeRefusal } from "./messages";
import { formatNumber, shortSha } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Dot } from "../../ui/Dot";
import { Spinner } from "../../ui/Spinner";
import { TextField } from "../../ui/TextField";
import { cx } from "../../ui/cx";
import styles from "./RepositoryField.module.css";

interface RepositoryFieldProps {
  value: string;
  onChange: (value: string) => void;
  onBlur: () => void;
  /** Opens the folder picker; resolves when it closed. */
  onBrowse: () => Promise<void>;
  preflight: Preflight;
  /** A message about the value itself (empty, or the core's refusal of the last submit). */
  error: string | undefined;
}

/** The repository path, a Browse button, and what a check of that path found (rules 2 and 4). */
export function RepositoryField({ value, onChange, onBlur, onBrowse, preflight, error }: RepositoryFieldProps) {
  const [browsing, setBrowsing] = useState(false);
  const refusal = preflight.status === "refused" ? describeRefusal(preflight.error) : undefined;

  return (
    <div className={styles.field}>
      <TextField
        label="Repository"
        font="mono"
        value={value}
        placeholder="/home/you/projects/app"
        spellCheck={false}
        autoComplete="off"
        hint={preflight.status === "idle" ? "A folder inside a git repository with at least one commit." : undefined}
        error={error ?? refusal}
        onChange={(event) => {
          onChange(event.target.value);
        }}
        onBlur={onBlur}
        trailing={
          <Button
            pending={browsing}
            onClick={() => {
              setBrowsing(true);
              void onBrowse().finally(() => {
                setBrowsing(false);
              });
            }}
          >
            Browse...
          </Button>
        }
      />
      <div className={styles.status} role="status">
        {preflight.status === "checking" ? (
          <p className={styles.checking}>
            <Spinner /> Checking repository...
          </p>
        ) : null}
        {preflight.status === "ok" ? <RepositorySummary repository={preflight.repository} /> : null}
      </div>
    </div>
  );
}

function RepositorySummary({ repository }: { repository: Extract<Preflight, { status: "ok" }>["repository"] }) {
  const dirty = repository.dirty_count > 0;
  return (
    <dl className={styles.summary}>
      <div className={styles.item}>
        <dt>Repository root</dt>
        <dd className="mono" title={repository.repo_root}>
          {repository.repo_root}
        </dd>
      </div>
      <div className={styles.item}>
        <dt>HEAD</dt>
        <dd className="mono">
          {repository.head_ref === null
            ? `${shortSha(repository.head_commit)} (detached)`
            : `${shortSha(repository.head_commit)} on ${repository.head_ref}`}
        </dd>
      </div>
      <div className={styles.item}>
        <dt>Working tree</dt>
        {dirty ? (
          <dd className={cx(styles.dirty, "tabular")}>
            <Dot kind="warning" />
            <span>
              {repository.dirty_count === 1
                ? "1 uncommitted change. Workers start from HEAD, without it."
                : `${formatNumber(repository.dirty_count)} uncommitted changes. Workers start from HEAD, without them.`}
            </span>
          </dd>
        ) : (
          <dd>Clean</dd>
        )}
      </div>
    </dl>
  );
}
