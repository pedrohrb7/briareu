import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { hasProblems } from "../../lib/orchestrationState";
import { NoteText, StateText } from "../../ui/StateText";

/** Running reuses the worker `running` look; finished is a success note, or a warning when workers had problems. */
export function OrchestrationStateText({
  summary,
  className,
}: {
  summary: Pick<OrchestrationSummary, "state" | "worker_counts">;
  className?: string;
}) {
  if (summary.state === "running") {
    return <StateText state="running" label="Running" {...(className === undefined ? {} : { className })} />;
  }
  return (
    <NoteText tone={hasProblems(summary) ? "warning" : "success"} {...(className === undefined ? {} : { className })}>
      Finished
    </NoteText>
  );
}
