import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";

/** Some worker of the orchestration did not succeed: a finished one is then not simply green. */
export function hasProblems(summary: Pick<OrchestrationSummary, "worker_counts">): boolean {
  const { failed, cancelled, interrupted } = summary.worker_counts;
  return failed + cancelled + interrupted > 0;
}
