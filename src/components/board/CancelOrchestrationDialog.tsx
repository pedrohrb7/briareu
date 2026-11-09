import { useRef, useState } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { useToast } from "../../ui/toastContext";
import {
  CANCEL_KEEP,
  CANCEL_ORCHESTRATION,
  CANCEL_ORCHESTRATION_FAILED,
  cancelOrchestrationText,
  cancelOrchestrationTitle,
} from "./messages";

/** The workers a cancellation stops with the leader: the ones that have not ended. */
function activeWorkers(summary: OrchestrationSummary): number {
  const counts = summary.worker_counts;
  return counts.queued + counts.starting + counts.running + counts.waiting;
}

interface CancelOrchestrationDialogProps {
  summary: OrchestrationSummary;
  open: boolean;
  /** Called when the user keeps going, and after the cancellation was asked for. */
  onClose: () => void;
}

/**
 * The confirmation of dialogs.html, shared by the header's More menu and the plan review's footer:
 * cancelling stops the leader and the workers still running and keeps every branch and worktree.
 */
export function CancelOrchestrationDialog({ summary, open, onClose }: CancelOrchestrationDialogProps) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [pending, setPending] = useState(false);
  const keep = useRef<HTMLButtonElement>(null);

  async function cancel(): Promise<void> {
    setPending(true);
    try {
      await store.cancelOrchestration(summary.id);
    } catch (raw) {
      toasts.push({ tone: "error", message: CANCEL_ORCHESTRATION_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setPending(false);
      onClose();
    }
  }

  return (
    <Dialog
      open={open}
      title={cancelOrchestrationTitle(summary.goal)}
      onClose={() => {
        if (!pending) {
          onClose();
        }
      }}
      initialFocus={keep}
      footer={
        <>
          <Button ref={keep} variant="ghost" onClick={onClose}>
            {CANCEL_KEEP}
          </Button>
          <Button
            variant="danger"
            pending={pending}
            onClick={() => {
              void cancel();
            }}
          >
            {CANCEL_ORCHESTRATION}
          </Button>
        </>
      }
    >
      <p>{cancelOrchestrationText(activeWorkers(summary))}</p>
    </Dialog>
  );
}
