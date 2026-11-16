import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";

import type { FirstCommitBrief } from "../../bindings/FirstCommitBrief";
import type { FirstCommitEntries } from "../../bindings/FirstCommitEntries";
import type { FirstCommitPreview } from "../../bindings/FirstCommitPreview";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { blockerOf, failureOf } from "../../lib/firstCommit";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { Dialog, type DialogSize } from "../../ui/Dialog";
import { cx } from "../../ui/cx";
import { Dot, type DotKind } from "../../ui/Dot";
import { visibleText } from "../diff/diffModel";
import { EntryTree } from "./EntryTree";
import styles from "./FirstCommitDialog.module.css";
import {
  attempted,
  blurred,
  canConfirm,
  confirmed,
  edited,
  failedWith,
  INITIAL,
  isEmptyCommit,
  needsTick,
  previewLoaded,
  reloading,
  ticked,
  visibleErrors,
  type DialogState,
  type Problem,
} from "./firstCommitModel";
import { FlaggedGroup } from "./FlaggedGroup";
import { IdentityFields } from "./IdentityFields";
import { Marked } from "./Marked";
import * as t from "./messages";
import { RefreshIcon } from "./RefreshIcon";

interface FirstCommitDialogProps {
  open: boolean;
  /** The folder the repository field checked (an `offered` refusal's `folder`). */
  folder: string;
  /** Cancel, Escape or the backdrop; nothing was written. */
  onClose: () => void;
  /** The commit exists; the caller closes the dialog, toasts and checks the folder again. */
  onCommitted: (commit: FirstCommitBrief) => void;
  /** The folder got a commit meanwhile (rule 73); the caller closes the dialog, toasts and checks again. */
  onAlreadyHasCommit: () => void;
}

/**
 * The dialog behind "Make the first commit..." (plan rules 68 to 73, spec Design 17.10): the
 * preview of what the commit would hold, the identity it is made with, "Check these first", the
 * confirmation that covers exactly the preview it was shown against, and the reasons it can fail.
 * Nothing is written until the confirmation, not even `git init`. No button is the dialog's
 * default: Enter in a field never confirms.
 */
export function FirstCommitDialog({ open, ...rest }: FirstCommitDialogProps) {
  return open ? <OpenFirstCommitDialog {...rest} /> : null;
}

/** The waiting steps keep a height of their own; the others take the content's, up to the window. */
const SIZE: Record<DialogState["step"], DialogSize> = {
  loading: "first-commit-reading",
  committing: "first-commit-committing",
  preview: "first-commit",
  error: "first-commit",
};

type OpenProps = Omit<FirstCommitDialogProps, "open">;

function problemOf(raw: unknown): Problem {
  const error = toApiCallError(raw).error;
  const failure = failureOf(error);
  if (failure !== null) {
    return { kind: "failed", failure };
  }
  const blocker = blockerOf(error);
  if (blocker !== null) {
    return { kind: "blocked", blocker };
  }
  return error.code === "preview_expired" ? { kind: "expired" } : { kind: "unknown", message: error.message };
}

function OpenFirstCommitDialog({ folder, onClose, onCommitted, onAlreadyHasCommit }: OpenProps) {
  const store = useAppStoreApi();
  const [state, setState] = useState<DialogState>(INITIAL);
  const [attempt, setAttempt] = useState(0);
  const identityBox = useRef<HTMLDivElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const retryButton = useRef<HTMLButtonElement>(null);

  const settleFailure = useCallback(
    (raw: unknown): void => {
      const problem = problemOf(raw);
      if (problem.kind === "blocked" && problem.blocker.kind === "has_commits") {
        onAlreadyHasCommit();
        return;
      }
      setState((current) => failedWith(current, problem));
    },
    [onAlreadyHasCommit],
  );

  // The preview, asked again on Refresh and Try again.
  useEffect(() => {
    let active = true;
    store.previewFirstCommit(folder).then(
      (preview) => {
        if (active) {
          setState((current) => previewLoaded(current, preview, false));
        }
      },
      (raw: unknown) => {
        if (active) {
          settleFailure(raw);
        }
      },
    );
    return () => {
      active = false;
    };
  }, [store, folder, attempt, settleFailure]);

  const reload = useCallback(() => {
    setState((current) => reloading(current));
    setAttempt((value) => value + 1);
  }, []);

  // Focus follows the step: the first empty identity field in a preview (Cancel when both are
  // filled), Cancel while reading, Try again after a failure. Once per step and per preview, never
  // while the user types.
  const step = state.step;
  const token = state.preview?.token;
  useEffect(() => {
    if (step === "preview") {
      const inputs = [...(identityBox.current?.querySelectorAll<HTMLInputElement>("input") ?? [])];
      (inputs.find((input) => input.value.trim() === "") ?? cancelButton.current)?.focus();
    } else if (step === "loading") {
      cancelButton.current?.focus();
    } else if (step === "error") {
      retryButton.current?.focus();
    }
  }, [step, token]);

  function cancelReading(): void {
    store.cancelFirstCommitPreview(folder).catch(() => undefined);
    onClose();
  }

  function dismiss(): void {
    if (state.step === "committing") {
      return;
    }
    if (state.step === "loading") {
      cancelReading();
      return;
    }
    onClose();
  }

  async function confirm(): Promise<void> {
    const next = confirmed(state, folder);
    if (next === null) {
      return;
    }
    setState(next.state);
    try {
      const outcome = await store.makeFirstCommit(next.params);
      switch (outcome.outcome) {
        case "committed":
          onCommitted(outcome.first_commit);
          break;
        case "changed":
          setState((current) => previewLoaded(current, outcome.preview, true));
          break;
        case "already_has_commit":
          onAlreadyHasCommit();
          break;
      }
    } catch (raw) {
      settleFailure(raw);
    }
  }

  const loadFolder = useCallback(
    (dir: string) => store.getFirstCommitEntries({ folder, token: token ?? "", dir, recursive: false }),
    [store, folder, token],
  );

  let body: ReactNode;
  let footer: ReactNode;
  switch (state.step) {
    case "loading":
      body = <Waiting status={t.READING} note={t.READING_NOTE} />;
      footer = (
        <Button ref={cancelButton} variant="ghost" onClick={cancelReading}>
          {t.CANCEL}
        </Button>
      );
      break;
    case "committing":
      body = <Waiting status={t.COMMITTING} note={t.COMMITTING_NOTE} progress />;
      footer = (
        <>
          <Button variant="ghost" disabled>
            {t.CANCEL}
          </Button>
          <Button variant="primary" pending disabled>
            {t.CONFIRM_PENDING}
          </Button>
        </>
      );
      break;
    case "error":
      body = state.problem === null ? null : <Failure problem={state.problem} />;
      footer = (
        <>
          <Button variant="ghost" onClick={onClose}>
            {t.CANCEL}
          </Button>
          <Button ref={retryButton} variant="primary" onClick={reload}>
            {t.TRY_AGAIN}
          </Button>
        </>
      );
      break;
    case "preview": {
      const preview = state.preview;
      if (preview === null || state.identity === null) {
        body = null;
        footer = null;
        break;
      }
      body = (
        <div className={styles.root}>
          {state.changed ? <Note kind="warning" role="status" text={t.changedSincePreview(preview)} /> : null}
          <p className={styles.will}>
            <Marked text={preview.action === "init_and_commit" ? t.WILL_INIT : t.WILL_COMMIT} />
          </p>
          <dl className={styles.facts}>
            <dt>{t.FOLDER}</dt>
            <dd className="mono" title={visibleText(preview.folder)}>
              <span className={styles.ellipsis}>{visibleText(preview.folder)}</span>
            </dd>
            <dt>{t.BRANCH}</dt>
            <dd className="mono">{visibleText(preview.branch)}</dd>
            <dt>{t.MESSAGE}</dt>
            <dd className="mono">{visibleText(preview.message)}</dd>
          </dl>
          <IdentityFields
            ref={identityBox}
            identity={state.identity}
            errors={visibleErrors(state)}
            onChange={(field, value) => {
              setState((current) => edited(current, field, value));
            }}
            onBlur={(field) => {
              setState((current) => blurred(current, field));
            }}
            onEnter={() => {
              setState((current) => attempted(current));
            }}
          />
          {isEmptyCommit(preview) ? <Note kind="idle" text={t.emptyFolder(preview)} /> : <Contents preview={preview} onRefresh={reload} loadFolder={loadFolder} />}
        </div>
      );
      footer = (
        <>
          {needsTick(preview) ? (
            <Checkbox
              className={styles.tick}
              label={t.CHECKED_FILES}
              checked={state.checked}
              onChange={(checked) => {
                setState((current) => ticked(current, checked));
              }}
            />
          ) : null}
          <Button ref={cancelButton} variant="ghost" onClick={onClose}>
            {t.CANCEL}
          </Button>
          <Button
            variant="primary"
            disabled={!canConfirm(state)}
            onClick={() => {
              void confirm();
            }}
          >
            {t.confirmLabel(preview)}
          </Button>
        </>
      );
      break;
    }
  }

  return (
    <Dialog open title={t.TITLE} size={SIZE[state.step]} onClose={dismiss} footer={footer}>
      {body}
    </Dialog>
  );
}

/** What the commit holds: the summary, "Check these first" and the tree with its As of line. */
function Contents({
  preview,
  onRefresh,
  loadFolder,
}: {
  preview: FirstCommitPreview;
  onRefresh: () => void;
  loadFolder: (dir: string) => Promise<FirstCommitEntries>;
}) {
  return (
    <>
      <div className={styles.summary}>
        <span className={styles.lead}>{t.summaryLead(preview.files, preview.bytes)}</span>
        {preview.top_gitignore ? null : <span>{t.NO_GITIGNORE}</span>}
        {preview.staged > 0 ? <span>{t.stagedIncluded(preview.staged)}</span> : null}
        {preview.nested_repositories.map((path) => (
          <span key={path}>
            <span className="mono">{visibleText(path.endsWith("/") ? path : `${path}/`)}</span> {t.NESTED_LEFT_OUT}
          </span>
        ))}
      </div>
      {preview.flagged.length > 0 ? <FlaggedGroup flagged={preview.flagged} omitted={preview.flagged_omitted} /> : null}
      <EntryTree
        key={preview.token}
        top={preview.top}
        flagged={preview.flagged}
        loadFolder={loadFolder}
        header={
          <>
            <span className="tabular">{t.asOf(preview.as_of)}</span>
            <Button size="sm" variant="ghost" icon={<RefreshIcon />} onClick={onRefresh}>
              {t.REFRESH}
            </Button>
          </>
        }
      />
    </>
  );
}

function Waiting({ status, note, progress = false }: { status: string; note: string; progress?: boolean }) {
  return (
    <div className={cx(styles.root, styles.waitRoot)}>
    <div className={styles.wait} role="status" aria-busy="true">
      <span className={styles.status}>
        <Dot kind="running" />
        {status}
      </span>
      {progress ? (
        <div className={styles.progress} role="progressbar" aria-label={status}>
          <i />
        </div>
      ) : null}
      <span className={styles.waitNote}>{note}</span>
    </div>
    </div>
  );
}

function Note({ kind, text, role }: { kind: DotKind; text: string; role?: "status" | "alert" }) {
  return (
    <div className={styles.note} {...(role === undefined ? {} : { role })}>
      <Dot kind={kind} className={styles.noteDot} />
      <span>
        <Marked text={text} />
      </span>
    </div>
  );
}

/** The reason in plain words, and what git or the hook printed in a scrollable block. */
function Failure({ problem }: { problem: Problem }) {
  if (problem.kind !== "failed") {
    const text =
      problem.kind === "blocked" ? t.BLOCKED[problem.blocker.kind] : problem.kind === "expired" ? t.EXPIRED : t.UNKNOWN_PROBLEM;
    return (
      <div className={styles.root}>
        <div className={styles.note} role="alert">
          <Dot kind="danger" className={styles.noteDot} />
          <span>
            {text}
            {problem.kind === "unknown" && problem.message !== "" ? ` ${visibleText(problem.message)}` : ""}
          </span>
        </div>
      </div>
    );
  }
  const { failure } = problem;
  const { lead, rest } = t.failureText(failure);
  const shown = failure.output.trim() === "" ? failure.message : failure.output;
  return (
    <div className={styles.root}>
      <div className={styles.note} role="alert">
        <Dot kind="danger" className={styles.noteDot} />
        <span>
          <b className={styles.strong}>{lead}</b> <Marked text={rest} />
        </span>
      </div>
      {shown.trim() === "" ? null : (
        <>
          <span className="label">{t.OUTPUT}</span>
          <div className={styles.output} tabIndex={0} role="region" aria-label={t.OUTPUT_LABEL}>
            {shown
              .split(/\r?\n/)
              .map((line) => visibleText(line))
              .join("\n")}
          </div>
        </>
      )}
    </div>
  );
}
