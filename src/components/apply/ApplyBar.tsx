import { useContext, useState, useSyncExternalStore } from "react";

import type { ApplyId } from "../../bindings/ApplyId";
import type { ApplyView } from "../../bindings/ApplyView";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { AppStoreContext } from "../../hooks/appStoreContext";
import { Button } from "../../ui/Button";
import { CopyButton } from "../../ui/CopyButton";
import { Dot } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { latestUndoWithLeft } from "./applyModel";
import styles from "./ApplyBar.module.css";
import * as t from "./messages";
import { UndoResult } from "./UndoResult";

const noSubscription = (): (() => void) => () => undefined;

/** The latest undo of this orchestration that left files, from the store when the page has one. */
function useUndoLeftovers(orchestrationId: string): ApplyView | null {
  const store = useContext(AppStoreContext);
  const subscribe = store === null ? noSubscription : store.subscribe;
  const read = (): ApplyView | null =>
    store === null
      ? null
      : latestUndoWithLeft(
          store.getState().details.get(orchestrationId)?.applies,
        );
  return useSyncExternalStore(subscribe, read, read);
}

interface ApplyBarProps {
  summary: OrchestrationSummary;
  onApply: () => void;
  onUndo: (applyId: ApplyId) => void;
  /** The undo of the newest apply is running. */
  undoing: boolean;
  onOpenFolder: () => void;
}

/** What the header line says about the folder: how much is not in it, and what the last apply was. */
function countText(summary: OrchestrationSummary): string {
  const apply = summary.apply;
  if (apply.in_flight) {
    return t.APPLYING_NOW;
  }
  if (apply.pending_subtasks > 0) {
    return t.pendingSubtasks(apply.pending_subtasks);
  }
  const last = apply.last;
  if (last !== null && last.state === "applied" && last.applied_at !== null) {
    return t.appliedAt(last.subtasks, last.applied_at);
  }
  return t.NOTHING_ACCEPTED;
}

/**
 * The second line of the orchestration header (running.html, `.applybar`): how much accepted work
 * is not in the folder, Apply to my folder, Undo last apply, Open folder, Copy path and the flag
 * of allowed git remotes. A manual orchestration has no accepted work or worktree of its own: its
 * results are applied from the cards, so only Undo and the flag show there.
 */
export function ApplyBar({
  summary,
  onApply,
  onUndo,
  undoing,
  onOpenFolder,
}: ApplyBarProps) {
  const manual = summary.mode === "manual";
  const apply = summary.apply;
  const undoable = apply.undoable_apply_id;
  const worktree = summary.orchestration_worktree;
  const canApply = !manual && apply.pending_subtasks > 0;
  // A manual orchestration has no Activity line for its undo, so the leftovers stay reachable here.
  const leftovers = useUndoLeftovers(summary.id);
  const [showing, setShowing] = useState(false);
  const showFiles = manual ? leftovers : null;
  if (
    manual &&
    undoable === null &&
    !summary.allow_git_remotes &&
    showFiles === null
  ) {
    return null;
  }
  return (
    <>
      <div className={styles.bar} role="group" aria-label={t.FOLDER_GROUP}>
        {showFiles === null ? null : (
          <p className={styles.count}>
            <Dot kind="idle" />
            <span>{t.undidToast(showFiles)}</span>
            <LinkButton
              onClick={() => {
                setShowing(true);
              }}
            >
              {t.SHOW_FILES}
            </LinkButton>
          </p>
        )}
        {manual ? null : (
          <p className={styles.count}>
            <Dot kind={canApply ? "accent" : "idle"} />
            <span>{countText(summary)}</span>
          </p>
        )}
        {summary.allow_git_remotes ? (
          <span className={styles.flag}>{t.GIT_REMOTES_ALLOWED}</span>
        ) : null}
        <span className={styles.spacer} />
        <div className={styles.actions}>
          {canApply ? (
            <Button
              size="sm"
              variant={summary.state === "running" ? "secondary" : "primary"}
              disabled={apply.in_flight || summary.repo_missing}
              onClick={onApply}
            >
              {t.APPLY_TO_FOLDER}
            </Button>
          ) : null}
          {undoable === null ? null : (
            <Button
              size="sm"
              pending={undoing}
              onClick={() => {
                onUndo(undoable);
              }}
            >
              {t.UNDO_LAST}
            </Button>
          )}
          {worktree === null || manual ? null : (
            <>
              <Button
                size="sm"
                variant="ghost"
                aria-label={t.OPEN_FOLDER_LABEL}
                onClick={onOpenFolder}
              >
                {t.OPEN_FOLDER}
              </Button>
              <CopyButton
                variant="text"
                value={worktree}
                label={t.COPY_PATH_LABEL}
                text={t.COPY_PATH}
              />
            </>
          )}
        </div>
      </div>
      <UndoResult
        apply={showing ? showFiles : null}
        onClose={() => {
          setShowing(false);
        }}
      />
    </>
  );
}
