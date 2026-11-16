import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import type { ApplyPreview } from "../../bindings/ApplyPreview";
import type { ApplyView } from "../../bindings/ApplyView";
import type { CodeDiff } from "../../bindings/CodeDiff";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dialog } from "../../ui/Dialog";
import { Notice } from "../../ui/Notice";
import { Spinner } from "../../ui/Spinner";
import { Tabs } from "../../ui/Tabs";
import { DiffFileList } from "../diff/DiffFileList";
import { visibleText } from "../diff/diffModel";
import { DiffPane, type FileDiffResult } from "../diff/DiffPane";
import { useOpenFolder } from "../diff/useOpenFolder";
import { useViewerFocus } from "../diff/useViewerFocus";
import {
  back,
  conflictItems,
  confirmationOf,
  confirmItems,
  failed,
  failureOf,
  firstToReview,
  groupsOf,
  INITIAL,
  loaded,
  previewItems,
  refresh,
  review,
  settled,
  started,
  type ApplyState,
  type Banner,
  type Failure,
} from "./applyModel";
import styles from "./ApplyDialog.module.css";
import { FileViews, type ConflictView } from "./FileViews";
import * as t from "./messages";

interface ApplyDialogProps {
  open: boolean;
  orchestrationId: OrchestrationId;
  /** A manual orchestration applies one worker's result ("Apply this result"). */
  workerId?: string | null;
  /** Cancel, Escape or the backdrop, outside the steps that write or go back. */
  onClose: () => void;
  /** The apply reached the folder; the dialog is closed by the caller. */
  onApplied: (apply: ApplyView) => void;
}

/**
 * The dialog behind every Apply to my folder (spec Design 10 and 16.9): the preview with the file
 * list and the diff beside it, the conflicts, the separate confirmation of conflict markers, the
 * apply itself and its errors. Nothing is written until Apply or the confirmation button.
 */
export function ApplyDialog({ open, ...rest }: ApplyDialogProps) {
  return open ? <OpenApplyDialog {...rest} /> : null;
}

type OpenProps = Omit<ApplyDialogProps, "open">;

function OpenApplyDialog({ orchestrationId, workerId = null, onClose, onApplied }: OpenProps) {
  const store = useAppStoreApi();
  const manual = workerId !== null;
  const [state, setState] = useState<ApplyState>(INITIAL);
  const [attempt, setAttempt] = useState(0);
  const applyButton = useRef<HTMLButtonElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const backButton = useRef<HTMLButtonElement>(null);

  // The preview, asked again on Refresh and Try again.
  useEffect(() => {
    let active = true;
    store
      .previewApply({ orchestration_id: orchestrationId, worker_id: workerId })
      .then((preview) => {
        if (active) {
          setState(loaded(preview));
        }
      })
      .catch((raw: unknown) => {
        if (active) {
          setState(failed(failureOf(toApiCallError(raw).error)));
        }
      });
    return () => {
      active = false;
    };
  }, [store, orchestrationId, workerId, attempt]);

  const reload = useCallback(() => {
    setState(refresh());
    setAttempt((value) => value + 1);
  }, []);

  // Focus follows the step: Cancel in the conflicts (the safe choice), Back in the confirmation
  // (Enter alone never confirms), Apply in the preview.
  const step = state.step;
  useEffect(() => {
    const target = step === "conflicts" ? cancelButton : step === "confirm_markers" ? backButton : step === "preview" ? applyButton : null;
    target?.current?.focus();
  }, [step]);

  async function submit(): Promise<void> {
    const next = started(state);
    if (next.state.step !== "applying") {
      return;
    }
    setState(next.state);
    try {
      const outcome = await store.apply({
        orchestration_id: orchestrationId,
        worker_id: workerId,
        token: next.state.preview.token,
        conflict_markers: next.confirmation,
      });
      const result = settled(next.state, outcome, Date.now());
      if ("done" in result) {
        onApplied(result.done);
      } else {
        setState(result.state);
      }
    } catch (raw) {
      setState(failed(failureOf(toApiCallError(raw).error)));
    }
  }

  function dismiss(): void {
    if (state.step === "applying") {
      return;
    }
    if (state.step === "confirm_markers") {
      setState(back(state));
      return;
    }
    onClose();
  }

  const title = manual ? t.APPLY_RESULT_TITLE : t.APPLY_TITLE;
  const common = { orchestrationId, workerId, onRefresh: reload };

  switch (state.step) {
    case "loading":
      return (
        <Dialog open title={title} size="apply" onClose={dismiss} footer={<Button variant="ghost" onClick={onClose}>{t.CANCEL}</Button>}>
          <div className={styles.root} aria-busy="true">
            <p className={styles.status} role="status">
              <Spinner /> {t.LOADING}
            </p>
          </div>
        </Dialog>
      );
    case "error":
      return (
        <Dialog
          open
          title={title}
          size="apply"
          onClose={dismiss}
          footer={
            <>
              <Button variant="ghost" onClick={onClose}>
                {t.CLOSE}
              </Button>
              <Button onClick={reload}>{state.failure.expired ? t.REFRESH : t.TRY_AGAIN}</Button>
            </>
          }
        >
          <div className={styles.root}>
            <FailureNotice failure={state.failure} />
          </div>
        </Dialog>
      );
    case "applying":
      return (
        <Dialog
          open
          title={t.APPLYING_TITLE}
          size="apply"
          onClose={dismiss}
          footer={
            <>
              <Button variant="ghost" disabled>
                {t.CANCEL}
              </Button>
              <Button variant="primary" pending disabled>
                {t.APPLYING_BUTTON}
              </Button>
            </>
          }
        >
          <div className={styles.root} aria-busy="true">
            <p className={styles.status} role="status">
              <Spinner /> {t.applyingFiles(state.preview.files.length)}
            </p>
            <p className={styles.note}>{t.APPLYING_NOTE}</p>
          </div>
        </Dialog>
      );
    case "preview":
      return (
        <Dialog
          open
          title={title}
          size="diff"
          onClose={dismiss}
          footer={
            <>
              <Button variant="ghost" ref={cancelButton} onClick={onClose}>
                {t.CANCEL}
              </Button>
              <Button variant="primary" ref={applyButton} onClick={() => void submit()}>
                {manual ? t.APPLY_RESULT_TITLE : t.APPLY}
              </Button>
            </>
          }
        >
          <PreviewStep preview={state.preview} banner={state.banner} manual={manual} {...common} />
        </Dialog>
      );
    case "conflicts":
      return (
        <Dialog
          open
          title={t.conflictsTitle(state.preview.conflicts.length)}
          size="diff"
          onClose={dismiss}
          initialFocus={cancelButton}
          footer={
            <>
              <Button variant="ghost" ref={cancelButton} onClick={onClose}>
                {t.CANCEL}
              </Button>
              <Button
                onClick={() => {
                  setState(review(state));
                }}
              >
                {t.REVIEW_MARKERS}
              </Button>
            </>
          }
        >
          <ConflictsStep preview={state.preview} banner={state.banner} {...common} />
        </Dialog>
      );
    case "confirm_markers": {
      const groups = groupsOf(state.preview.conflicts);
      const label = groups.withMarkers.length > 0 ? t.writeMarkers(groups.withMarkers.length) : t.keepYours(groups.keepYours.length);
      return (
        <Dialog
          open
          title={t.CONFIRM_TITLE}
          size="diff"
          onClose={dismiss}
          initialFocus={backButton}
          footer={
            <>
              <Button variant="ghost" ref={backButton} onClick={dismiss}>
                {t.BACK}
              </Button>
              <Button variant="ghost" onClick={onClose}>
                {t.CANCEL}
              </Button>
              <Button variant="danger" onClick={() => void submit()}>
                {label}
              </Button>
            </>
          }
        >
          <ConfirmStep preview={state.preview} {...common} />
        </Dialog>
      );
    }
  }
}

interface StepProps {
  orchestrationId: OrchestrationId;
  workerId: string | null;
  onRefresh: () => void;
}

/** A banner above the content: the folder changed (rule 27), or the confirmation is void (rule 56). */
function BannerNotice({ banner, previewAt }: { banner: Banner | null; previewAt: number }) {
  if (banner === null) {
    return null;
  }
  return (
    <Notice tone="warning" role="status">
      <p>{banner.kind === "changed" ? t.changedSince(banner.branch) : t.CONFIRMATION_VOID}</p>
      {banner.kind === "confirmation_void" ? <p>{t.recomputedAt(previewAt)}</p> : null}
    </Notice>
  );
}

function FailureNotice({ failure }: { failure: Failure }) {
  const failedApply = failure.failed;
  const text = failure.expired
    ? t.EXPIRED
    : failure.blocker !== null
      ? t.blockerText(failure.blocker)
      : failedApply !== null
        ? [failedApply.rollback?.message ?? failure.message, t.ROLLED_BACK, ...(failedApply.rollback !== null && failedApply.rollback.left.length > 0 ? [t.rolledBackWithLeft(failedApply.rollback.left)] : [])].join(" ")
        : failure.message;
  return (
    <Notice tone={failure.expired ? "warning" : "danger"} title={failedApply === null ? undefined : t.FAILED_TITLE} role="alert">
      <p className={styles.reason}>{text}</p>
    </Notice>
  );
}

/** The folder, what the apply brings, and what changed since an earlier preview. */
function Where({ preview, manual, banner }: { preview: ApplyPreview; manual: boolean; banner: Banner | null }) {
  const subtasks = preview.subtasks.length;
  return (
    <>
      <BannerNotice banner={banner} previewAt={preview.as_of} />
      <p className={styles.where}>
        <span className="mono">{visibleText(preview.folder)}</span> {t.onBranch(preview.folder_branch)}
      </p>
      <p className={styles.brings}>
        {t.bringsText(manual, preview.subtasks, preview.files.length)}
        {preview.branch_differs ? ` ${t.startedFrom(preview.start_branch)}` : ""}
        {banner?.kind === "changed" ? ` ${t.changedCounts(subtasks, preview.files.length)}` : ""}
      </p>
    </>
  );
}

function unchangedDiff(path: string): CodeDiff {
  return { path, old_path: null, change: "unchanged", old: null, new: null, mode: null, added: null, removed: null, body: { kind: "no_text_change" } };
}

function PreviewStep({ preview, banner, manual, orchestrationId, workerId, onRefresh }: StepProps & { preview: ApplyPreview; banner: Banner | null; manual: boolean }) {
  const store = useAppStoreApi();
  const openFolder = useOpenFolder(orchestrationId);
  const items = useMemo(() => previewItems(preview), [preview]);
  const load = useCallback(
    async (path: string, whole: boolean): Promise<FileDiffResult> => {
      const result = await store.getApplyDiff({
        orchestration_id: orchestrationId,
        worker_id: workerId,
        token: preview.token,
        path,
        whole_file: whole ? "write" : null,
      });
      const view = result.view;
      if (view.kind === "write") {
        return view.combined ? { diff: view.diff, what: t.COMBINED_WITH_YOURS, note: t.COMBINED_NOTE } : { diff: view.diff };
      }
      if (view.kind === "already_in_folder") {
        return { diff: unchangedDiff(path), what: t.ALREADY_IN_FOLDER, note: t.ALREADY_IN_FOLDER_NOTE };
      }
      return { diff: view.yours };
    },
    [store, orchestrationId, workerId, preview.token],
  );
  return (
    <div className={cx(styles.root, styles.diff)}>
      <Where preview={preview} manual={manual} banner={banner} />
      <DiffPane
        layout="side"
        listLabel={t.FILES_LABEL}
        files={items}
        load={load}
        resetKey={preview.token}
        onOpenFolder={openFolder}
        onRefresh={onRefresh}
        listHeader={
          <div className={styles.asOf}>
            <span className="tabular">{t.asOf(preview.as_of)}</span>
            <Button size="sm" variant="ghost" onClick={onRefresh}>
              {t.REFRESH}
            </Button>
          </div>
        }
      />
      <p className={styles.note}>{t.FOOT_NOTE}</p>
    </div>
  );
}

function ConflictsStep({ preview, banner, orchestrationId, workerId, onRefresh }: StepProps & { preview: ApplyPreview; banner: Banner | null }) {
  const items = useMemo(() => conflictItems(preview.conflicts, t.GROUP_CONFLICTS), [preview.conflicts]);
  const [chosen, setSelected] = useState<string | null>(preview.conflicts[0]?.path ?? null);
  // A recomputed preview (the folder changed) may no longer hold the file that was selected.
  const selected = preview.conflicts.some((candidate) => candidate.path === chosen) ? chosen : (preview.conflicts[0]?.path ?? null);
  const [tab, setTab] = useState<ConflictView>("markers");
  const { list: listRef, view: viewRef, open: focusViewer, onViewKeyDown } = useViewerFocus();
  const conflict = preview.conflicts.find((candidate) => candidate.path === selected);
  const tabs = [
    { id: "yours", label: t.TAB_YOURS },
    { id: "agents", label: t.TAB_AGENTS },
    { id: "markers", label: t.TAB_MARKERS },
  ] as const;
  const caption =
    tab === "yours" ? t.CAPTION_YOURS : tab === "agents" ? t.CAPTION_AGENTS : conflict?.resolution === "markers" ? t.CAPTION_MARKERS : t.CAPTION_KEEPS_YOURS;
  return (
    <div className={cx(styles.root, styles.diff)}>
      <BannerNotice banner={banner} previewAt={preview.as_of} />
      <p className={styles.brings}>{banner?.kind === "confirmation_void" ? t.CONFLICTS_INTRO_SHORT : t.CONFLICTS_INTRO}</p>
      <div className={styles.split}>
        <div className={styles.listColumn}>
          <DiffFileList
            ref={listRef}
            label={t.CONFLICT_FILES_LABEL}
            files={items}
            selected={selected}
            onOpen={(path) => {
              setSelected(path);
              focusViewer();
            }}
          />
          <p className={styles.note}>{t.moreApply(preview.files.length)}</p>
        </div>
        <div className={styles.views}>
          {selected === null ? null : (
            <Tabs label={t.TABS_LABEL} tabs={tabs} value={tab} onValueChange={setTab} className={styles.tabs}>
              <p className={styles.caption}>{caption}</p>
              <div ref={viewRef} className={styles.viewer} tabIndex={-1} onKeyDown={onViewKeyDown}>
                <FileViews key={`${tab}:${selected}:${preview.token}`} orchestrationId={orchestrationId} workerId={workerId} token={preview.token} path={selected} view={tab} onRefresh={onRefresh} />
              </div>
              <p className={styles.rule}>{conflict?.resolution === "markers" ? t.RULE_MARKERS : t.RULE_KEEPS_YOURS}</p>
            </Tabs>
          )}
        </div>
      </div>
      <p className={styles.warning}>{t.WARNING_MARKERS}</p>
    </div>
  );
}

function ConfirmStep({ preview, orchestrationId, workerId, onRefresh }: StepProps & { preview: ApplyPreview }) {
  const items = useMemo(() => confirmItems(preview, t.GROUP_GET_MARKERS, t.GROUP_KEEP_YOURS), [preview]);
  const [chosen, setSelected] = useState<string | null>(firstToReview(preview));
  const selected = preview.conflicts.some((candidate) => candidate.path === chosen) ? chosen : firstToReview(preview);
  const { list: listRef, view: viewRef, open: focusViewer, onViewKeyDown } = useViewerFocus();
  const groups = groupsOf(preview.conflicts);
  const confirmation = confirmationOf(preview);
  const conflict = preview.conflicts.find((candidate) => candidate.path === selected);
  let caption: ReactNode = null;
  if (selected !== null && conflict !== undefined) {
    caption = conflict.resolution === "markers" ? t.confirmCaption(selected) : t.CAPTION_KEEPS_YOURS;
  }
  return (
    <div className={cx(styles.root, styles.diff)}>
      <p className={styles.brings}>{confirmation.with_markers > 0 ? t.CONFIRM_INTRO : t.CONFIRM_INTRO_NONE}</p>
      <div className={styles.split}>
        <div className={styles.listColumn}>
          <DiffFileList
            ref={listRef}
            label={t.CONFLICT_FILES_LABEL}
            files={items}
            selected={selected}
            onOpen={(path) => {
              setSelected(path);
              focusViewer();
            }}
          />
          <p className={styles.note}>{t.moreApply(preview.files.length)}</p>
        </div>
        <div className={styles.views}>
          <p className={styles.caption}>{caption}</p>
          <div ref={viewRef} className={styles.viewer} tabIndex={-1} onKeyDown={onViewKeyDown}>
            {selected === null ? null : (
              <FileViews key={`${selected}:${preview.token}`} confirming orchestrationId={orchestrationId} workerId={workerId} token={preview.token} path={selected} view="markers" onRefresh={onRefresh} />
            )}
          </div>
        </div>
      </div>
      <p className={styles.warning}>{groups.withMarkers.length > 0 ? t.CONFIRM_WARNING : t.CONFIRM_WARNING_NONE}</p>
    </div>
  );
}
