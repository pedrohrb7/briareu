import { useRef, useState } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { MoreIcon } from "../../ui/icons";
import { Menu } from "../../ui/Menu";
import { useToast } from "../../ui/toastContext";
import {
  CANCEL_KEEP,
  CANCEL_ORCHESTRATION,
  CANCEL_ORCHESTRATION_FAILED,
  cancelOrchestrationText,
  cancelOrchestrationTitle,
  MORE_LABEL,
} from "./messages";

/** The workers a cancellation stops with the leader: the ones that have not ended. */
function activeWorkers(summary: OrchestrationSummary): number {
  const counts = summary.worker_counts;
  return counts.queued + counts.starting + counts.running + counts.waiting;
}

/**
 * The header's "More" menu of a leader orchestration. Cancelling asks first, with the dialog of
 * dialogs.html; the core refuses it for a manual orchestration, which therefore has no menu.
 */
export function OrchestrationMenu({ summary }: { summary: OrchestrationSummary }) {
  const store = useAppStoreApi();
  const toasts = useToast();
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState(false);
  const keep = useRef<HTMLButtonElement>(null);
  const ended = summary.stage === "completed" || summary.stage === "cancelled";

  async function cancel(): Promise<void> {
    setPending(true);
    try {
      await store.cancelOrchestration(summary.id);
    } catch (raw) {
      toasts.push({ tone: "error", message: CANCEL_ORCHESTRATION_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setPending(false);
      setAsking(false);
    }
  }

  return (
    <>
      <Menu
        label={MORE_LABEL}
        icon={<MoreIcon />}
        items={[
          {
            id: "cancel",
            label: CANCEL_ORCHESTRATION,
            tone: "danger",
            disabled: ended,
            onSelect: () => {
              setAsking(true);
            },
          },
        ]}
      />
      <Dialog
        open={asking}
        title={cancelOrchestrationTitle(summary.goal)}
        onClose={() => {
          if (!pending) {
            setAsking(false);
          }
        }}
        initialFocus={keep}
        footer={
          <>
            <Button
              ref={keep}
              variant="ghost"
              onClick={() => {
                setAsking(false);
              }}
            >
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
    </>
  );
}
