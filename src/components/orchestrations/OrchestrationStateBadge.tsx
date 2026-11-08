import type { OrchestrationState } from "../../bindings/OrchestrationState";
import { Badge } from "../../ui/Badge";
import { CheckIcon } from "../../ui/icons";
import { StateBadge } from "../../ui/StateBadge";

/** Running reuses the worker `running` look (dot and label); finished is a neutral check. */
export function OrchestrationStateBadge({ state }: { state: OrchestrationState }) {
  return state === "running" ? (
    <StateBadge state="running" label="Running" />
  ) : (
    <Badge icon={<CheckIcon />}>Finished</Badge>
  );
}
