import { useState } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { MoreIcon } from "../../ui/icons";
import { Menu } from "../../ui/Menu";
import { CancelOrchestrationDialog } from "./CancelOrchestrationDialog";
import { CANCEL_ORCHESTRATION, MORE_LABEL } from "./messages";

/**
 * The header's "More" menu of a leader orchestration. Cancelling asks first, with the dialog of
 * dialogs.html; the core refuses it for a manual orchestration, which therefore has no menu.
 */
export function OrchestrationMenu({ summary }: { summary: OrchestrationSummary }) {
  const [asking, setAsking] = useState(false);
  const ended = summary.stage === "completed" || summary.stage === "cancelled";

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
      <CancelOrchestrationDialog
        summary={summary}
        open={asking}
        onClose={() => {
          setAsking(false);
        }}
      />
    </>
  );
}
