// The plan review (plan.html) and the replan review (replan.html) opened through the orchestration
// page, against a transport that serves one leader orchestration.

import type { OrchestrationDetail } from "../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../bindings/OrchestrationSummary";
import type { PlanSubtaskView } from "../bindings/PlanSubtaskView";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { SubtaskView } from "../bindings/SubtaskView";
import { OrchestrationPage } from "../pages/OrchestrationPage";
import type { FakeTransport } from "./fakeTransport";
import { leaderWorker, planSubtask, planVersion, subtask, summary, zeroUsage } from "./fixtures";
import { readyTransport, renderWithStore } from "./render";

export const GOAL = "Add a CSV export to the sales report";

export const MINUTE = 60_000;

/** An orchestration whose first plan (or a replan) waits for the user. */
export function reviewSummary(overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary {
  return summary("o1", {
    goal: GOAL,
    mode: "leader",
    stage: "awaiting_approval",
    orchestration_branch: "briareu/add-csv-export-1a2b3c4d",
    leader: { worker_id: "lw", provider: "claude_code", model: "opus", state: "idle", usage: zeroUsage, usage_final: false, cost_usd: null, cost_final: false },
    needs_user: { plan_version: 1, questions: [], review: null, leader_action: null, notices: 0 },
    ...overrides,
  });
}

/** The four subtasks of plan.html. */
export function firstPlanSubtasks(): PlanSubtaskView[] {
  return [
    planSubtask("s1", {
      title: "Export endpoint",
      brief: "Add GET /api/reports/sales/export that returns the report under the current filters as CSV. Reuse SalesQuery.",
      model: "claude-sonnet-5-5",
    }),
    planSubtask("s2", { title: "CSV formatter", brief: "Create src/server/csv.ts with toCsvRows(rows, columns).", model: "claude-haiku-5-5" }),
    planSubtask("s3", {
      title: "Export button",
      brief: 'Add an "Export CSV" button to the report toolbar that calls the endpoint.',
      model: "claude-haiku-5-5",
      depends_on: ["s1"],
    }),
    planSubtask("s4", { title: "Endpoint tests", brief: "Integration tests for the export endpoint.", model: "claude-haiku-5-5", depends_on: ["s1", "s3"] }),
  ];
}

export function firstPlan(overrides: Partial<PlanVersionView> = {}, subtasks: PlanSubtaskView[] = firstPlanSubtasks()): PlanVersionView {
  return planVersion("o1", 1, subtasks, {
    created_at: Date.now() - 2 * MINUTE - 1000,
    rationale: "The report already filters with SalesQuery, so the endpoint reuses it.",
    ...overrides,
  });
}

interface Served {
  summary?: OrchestrationSummary;
  plans: PlanVersionView[];
  subtasks?: SubtaskView[];
}

export function detailOf({ summary: head = reviewSummary(), plans, subtasks = [] }: Served): OrchestrationDetail {
  return {
    cursor: 5,
    summary: head,
    tasks: [],
    workers: [leaderWorker("lw", "o1")],
    subtasks,
    plans,
    questions: [],
    checks: [],
    summaries: [],
    leader_messages: [],
    applies: [],
    notices: [],
  };
}

export function serveReview(served: Served): FakeTransport {
  const head = served.summary ?? reviewSummary();
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [head] })
    .on("get_orchestration", detailOf(served))
    .on("get_worker_log", { entries: [], last_seq: 0, more: false })
    .on("get_raw_lines", { lines: [], more: false });
}

export function openReview(transport: FakeTransport) {
  const ui = renderWithStore(<OrchestrationPage id="o1" />, transport);
  ui.store.selectView({ kind: "orchestration", id: "o1" });
  return ui;
}

/** The orchestration once the plan was approved: running, nothing waits. */
export function afterApproval(plans: PlanVersionView[], subtasks: SubtaskView[] = [subtask("s1")]): OrchestrationDetail {
  return detailOf({
    summary: reviewSummary({
      stage: "running",
      last_event_id: 90,
      needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 },
    }),
    plans: plans.map((plan) => ({ ...plan, status: "approved", last_event_id: 90 })),
    subtasks,
  });
}
