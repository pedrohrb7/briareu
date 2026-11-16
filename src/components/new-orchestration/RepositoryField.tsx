import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";

import type { RepoPreflight } from "../../bindings/RepoPreflight";
import type { Preflight } from "../../hooks/useRepositoryPreflight";
import { formatNumber, shortSha } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Dot } from "../../ui/Dot";
import { TextField } from "../../ui/TextField";
import { cx } from "../../ui/cx";
import { visibleText } from "../diff/diffModel";
import {
  CHECKING_REPOSITORY,
  describeRefusal,
  MAKE_FIRST_COMMIT,
  REPOSITORY_NOTE,
  REPOSITORY_ROOT_PLACEHOLDER,
  type RepositoryRefusal,
} from "./messages";
import styles from "./RepositoryField.module.css";

interface RepositoryFieldProps {
  /** `leader` has a Browse button, a line saying what the check found and the note of rule 22; `manual` has the line only. */
  variant: "leader" | "manual";
  value: string;
  onChange: (value: string) => void;
  onBlur: () => void;
  /** Opens the folder picker; resolves when it closed. */
  onBrowse: () => Promise<void>;
  preflight: Preflight;
  /** A message about the value itself (empty, or the core's refusal of the last submit). */
  error: string | undefined;
  /** **Make the first commit...** was chosen for `folder` (an `offered` refusal, rule 58). */
  onMakeFirstCommit: (folder: string) => void;
  /** A counter the page bumps to bring focus back to the input (the opener of the dialog is gone by then). */
  focusRequest: number;
  /** Id of the note of rule 22 when the page draws it outside the field (manual form). */
  describedBy?: string;
}

/**
 * The repository path and what the check found (rules 2, 4, 58 and 59): the branch and tree for a
 * repository, the refusal in words, and **Make the first commit...** where it is offered. Under it,
 * always, the note of rule 22: inside the field's hint in the leader form (so the input is described
 * by it), and in the manual form drawn by the page across both columns of the row (new-manual.html),
 * which is why this component leaves it out there.
 */
export function RepositoryField({
  variant,
  value,
  onChange,
  onBlur,
  onBrowse,
  preflight,
  error,
  onMakeFirstCommit,
  focusRequest,
  describedBy,
}: RepositoryFieldProps) {
  const [browsing, setBrowsing] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const seenFocusRequest = useRef(focusRequest);
  const refusal = preflight.status === "refused" ? describeRefusal(preflight.error) : undefined;

  useEffect(() => {
    if (seenFocusRequest.current !== focusRequest) {
      seenFocusRequest.current = focusRequest;
      root.current?.querySelector("input")?.focus();
    }
  }, [focusRequest]);

  const message = error ?? (refusal?.kind === "error" ? refusal.text : undefined);
  const status = message === undefined ? statusLine(preflight, refusal, variant, onMakeFirstCommit) : undefined;

  return (
    <div ref={root} className={styles.root}>
      <TextField
        label="Repository"
        font="mono"
        value={value}
        placeholder="/home/you/projects/app"
        spellCheck={false}
        autoComplete="off"
        hint={
          variant === "manual" && status === undefined ? undefined : (
            <span className={styles.hint}>
              {status}
              {variant === "manual" ? null : <span>{REPOSITORY_NOTE}</span>}
            </span>
          )
        }
        error={message}
        describedBy={describedBy}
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
    </div>
  );
}

/** One quiet line under the field: what the check found, or why the folder cannot be used yet. */
function statusLine(
  preflight: Preflight,
  refusal: RepositoryRefusal | undefined,
  variant: "leader" | "manual",
  onMakeFirstCommit: (folder: string) => void,
): ReactNode {
  if (preflight.status === "checking") {
    return variant === "leader" ? <span className={styles.status}>{CHECKING_REPOSITORY}</span> : undefined;
  }
  if (refusal?.kind === "state") {
    return (
      <span className={styles.state} role="status">
        <span className={cx(styles.status, styles.warn)}>
          <Dot kind="warning" className={styles.dot} />
          <span className={styles.sentence}>{sentence(refusal)}</span>
        </span>
        {refusal.offer === null ? null : (
          <Button
            size="sm"
            onClick={() => {
              if (refusal.offer !== null) {
                onMakeFirstCommit(refusal.offer.folder);
              }
            }}
          >
            {MAKE_FIRST_COMMIT}
          </Button>
        )}
      </span>
    );
  }
  // The manual form is the bare field: it says nothing about a repository that works.
  if (preflight.status !== "ok" || variant === "manual") {
    return undefined;
  }
  const { repository } = preflight;
  const dirty = repository.dirty_count > 0;
  return (
    <span className={cx(styles.status, dirty ? styles.warn : styles.ok)} role="status">
      <Dot kind={dirty ? "warning" : "success"} className={styles.dot} />
      {describeFound(repository)}
    </span>
  );
}

/** The sentence, with the folder it names drawn as code and any control character made visible. */
function sentence(refusal: Extract<RepositoryRefusal, { kind: "state" }>): ReactNode {
  if (refusal.root === null) {
    return refusal.text;
  }
  const [before = "", after = ""] = refusal.text.split(REPOSITORY_ROOT_PLACEHOLDER);
  return (
    <Fragment>
      {before}
      <span className="mono">{visibleText(refusal.root)}</span>
      {after}
    </Fragment>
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
