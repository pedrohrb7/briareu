import { useCallback, useMemo, useState, type ReactNode } from "react";

import type { ApplyId } from "../../bindings/ApplyId";
import type { ApplyView } from "../../bindings/ApplyView";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { useToast } from "../../ui/toastContext";
import { ApplyActionsContext, type ApplyActions } from "./applyActionsContext";
import { ApplyDialog } from "./ApplyDialog";
import * as t from "./messages";
import { UndoResult } from "./UndoResult";

/** The words of a failed undo: the blocker when the core named one, else the core's message. */
function undoFailure(raw: unknown): string {
  const error = toApiCallError(raw).error;
  if (error.details?.kind === "apply_blocked") {
    return t.blockerText(error.details.blocker);
  }
  return error.message;
}

/**
 * Owns the apply dialog and the undo of one orchestration page, so the header, the final review,
 * the board and the activity all reach them through `useApplyActions` and a dialog or a toast
 * outlives the screen that opened it.
 */
export function ApplyActionsProvider({ orchestrationId, children }: { orchestrationId: OrchestrationId; children: ReactNode }) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [dialog, setDialog] = useState<{ workerId: string | null } | null>(null);
  const [undoing, setUndoing] = useState<ApplyId | null>(null);
  const [undone, setUndone] = useState<ApplyView | null>(null);

  const undo = useCallback(
    (applyId: ApplyId) => {
      setUndoing(applyId);
      store
        .undoApply({ orchestration_id: orchestrationId, apply_id: applyId })
        .then((view) => {
          const left = view.undo?.left.length ?? 0;
          toasts.push({
            tone: "success",
            message: t.undidToast(view),
            ...(left > 0 ? { action: { label: t.SHOW_FILES, onAction: () => { setUndone(view); } } } : {}),
          });
        })
        .catch((raw: unknown) => {
          toasts.push({ tone: "error", message: t.UNDO_FAILED, detail: undoFailure(raw) });
        })
        .finally(() => {
          setUndoing(null);
        });
    },
    [store, orchestrationId, toasts],
  );

  const onApplied = useCallback(
    (apply: ApplyView) => {
      setDialog(null);
      toasts.push({
        tone: "success",
        message: t.appliedToast(apply),
        ...(apply.undoable ? { action: { label: t.UNDO, onAction: () => { undo(apply.id); } } } : {}),
      });
    },
    [toasts, undo],
  );

  const actions = useMemo<ApplyActions>(
    () => ({
      openApply: (workerId = null) => {
        setDialog({ workerId });
      },
      undo,
      undoing,
    }),
    [undo, undoing],
  );

  return (
    <ApplyActionsContext value={actions}>
      {children}
      <ApplyDialog
        open={dialog !== null}
        orchestrationId={orchestrationId}
        workerId={dialog?.workerId ?? null}
        onClose={() => {
          setDialog(null);
        }}
        onApplied={onApplied}
      />
      <UndoResult
        apply={undone}
        onClose={() => {
          setUndone(null);
        }}
      />
    </ApplyActionsContext>
  );
}
