import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { OrchestrationDetail } from "../../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { ReviewSummaryView } from "../../bindings/ReviewSummaryView";
import { OrchestrationPage } from "../../pages/OrchestrationPage";
import { check, leaderWorker, reviewSummary, summary, zeroUsage } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";

const GOAL = "Add a CSV export to the sales report";

function awaiting(overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary {
  return summary("o1", {
    goal: GOAL,
    mode: "leader",
    stage: "awaiting_review",
    orchestration_branch: "briareu/add-csv-export-1a2b3c4d",
    leader: { worker_id: "lw", provider: "claude_code", model: "opus", state: "idle", usage: zeroUsage, usage_final: false, cost_usd: null, cost_final: false },
    needs_user: { plan_version: null, questions: [], review: "r1", leader_action: null },
    ...overrides,
  });
}

const round1 = (overrides: Partial<ReviewSummaryView> = {}): ReviewSummaryView =>
  reviewSummary("o1", "r1", 1, {
    body: {
      subtasks: [
        { ref: "s1", title: "Export endpoint", summary: "Streams CSV with the report's filters, reusing SalesQuery." },
        { ref: "s2", title: "CSV formatter", summary: "RFC 4180 quoting, ISO dates, dot decimals; 14 unit tests." },
      ],
      checks: ["c1"],
      known_issues: "Exports over about 100 000 rows are built in memory.",
      verdict: "ready",
      recommendation: "Both checks pass.",
    },
    changed_files: [
      { path: "src/server/csv.ts", status: "added", added: 86, removed: 0 },
      { path: "src/server/reports.ts", status: "modified", added: 31, removed: 4 },
      { path: "logo.png", status: "added", added: null, removed: null },
    ],
    ...overrides,
  });

const finished = check("o1", "c1", {
  commands: ["npm test", "npm run lint"],
  state: "finished",
  ended_at: 5_000,
  results: [
    { command: "npm test", exit_code: 0, signal: null, duration_ms: 18_200, timed_out: false, output: "14 passed", output_truncated: false, output_seq: 7 },
    { command: "npm run lint", exit_code: 1, signal: null, duration_ms: 6_100, timed_out: false, output: "2 problems", output_truncated: false, output_seq: 8 },
  ],
});

function serve(review: ReviewSummaryView = round1(), orchestration: OrchestrationSummary = awaiting()) {
  const detail: OrchestrationDetail = {
    cursor: 5,
    summary: orchestration,
    tasks: [],
    workers: [leaderWorker("lw", "o1")],
    subtasks: [],
    plans: [],
    questions: [],
    checks: [finished],
    summaries: [review],
    leader_messages: [],
  };
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [orchestration] })
    .on("get_orchestration", detail)
    .on("get_worker_log", { entries: [], last_seq: 0, more: false });
}

function open(transport = serve()) {
  const rendered = renderWithStore(<OrchestrationPage id="o1" />, transport);
  rendered.store.selectView({ kind: "orchestration", id: "o1" });
  return rendered;
}

describe("the final summary", () => {
  it("fills the main area with the verdict, what each subtask did and the known issues", async () => {
    open();
    expect(await screen.findByRole("heading", { level: 2, name: "The leader's summary" })).toBeInTheDocument();
    expect(screen.getByText("round 1")).toBeInTheDocument();
    expect(screen.getByText("Ready to merge")).toBeInTheDocument();
    expect(screen.getByText("Both checks pass.")).toBeInTheDocument();
    expect(screen.getByText("Export endpoint")).toBeInTheDocument();
    expect(screen.getByText("RFC 4180 quoting, ISO dates, dot decimals; 14 unit tests.")).toBeInTheDocument();
    expect(screen.getByText("Exports over about 100 000 rows are built in memory.")).toBeInTheDocument();
    // Its own inbox row and the views are not drawn while it is open.
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
  });

  it("names a verdict with issues, or not ready, in its own words", async () => {
    const { unmount } = open(serve(round1({ body: { ...round1().body, verdict: "ready_with_issues" } })));
    expect(await screen.findByText("Ready, with known issues")).toBeInTheDocument();
    unmount();
    open(serve(round1({ body: { ...round1().body, verdict: "not_ready" } })));
    expect(await screen.findByText("Not ready to merge")).toBeInTheDocument();
  });

  it("lists every command of the checks that back it, with the failure in words, and opens its output", async () => {
    const { user } = open();
    await screen.findByRole("heading", { name: "The leader's summary" });
    expect(screen.getByText("npm test")).toBeInTheDocument();
    expect(screen.getByText("exit 1")).toBeInTheDocument();
    expect(screen.getByText("18.2 s")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Output of npm run lint" }));
    const dialog = await screen.findByRole("dialog", { name: "Output of npm run lint" });
    expect(within(dialog).getByText("2 problems")).toBeInTheDocument();
  });

  it("counts the changed files, with their status and line counts", async () => {
    open();
    await screen.findByRole("heading", { name: "The leader's summary" });
    expect(screen.getByText("Changed 3 files")).toBeInTheDocument();
    expect(screen.getByText("+86")).toBeInTheDocument();
    expect(screen.getByText("+31 -4")).toBeInTheDocument();
    expect(screen.getByText("src/server/csv.ts").parentElement).toHaveTextContent(/added/);
    // A binary file has no counts.
    expect(screen.getByText("logo.png").nextElementSibling).toBeNull();
  });

  it("approves the result", async () => {
    const transport = serve().on("approve_result", {
      cursor: 6,
      summary: awaiting({ stage: "completed", needs_user: { plan_version: null, questions: [], review: null, leader_action: null } }),
      tasks: [],
      workers: [],
      subtasks: [],
      plans: [],
      questions: [],
      checks: [],
      summaries: [round1({ state: "approved", decided_at: 6_000 })],
      leader_messages: [],
    });
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Approve result" }));
    expect(transport.callsTo("approve_result")).toEqual([{ method: "approve_result", params: { orchestration_id: "o1", summary_id: "r1" } }]);
  });

  it("asks for changes through a dialog that needs words, and sends them with Ctrl+Enter", async () => {
    const transport = serve().on("request_changes", {
      cursor: 6,
      summary: awaiting({ stage: "planning", needs_user: { plan_version: null, questions: [], review: null, leader_action: null } }),
      tasks: [],
      workers: [],
      subtasks: [],
      plans: [],
      questions: [],
      checks: [],
      summaries: [round1({ state: "changes_requested", feedback: "Stream big exports" })],
      leader_messages: [],
    });
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Request changes" }));
    const dialog = await screen.findByRole("dialog", { name: "Ask for changes" });
    await user.click(within(dialog).getByRole("button", { name: "Request changes" }));
    expect(within(dialog).getByText("Write what should change.")).toBeInTheDocument();
    await user.type(within(dialog).getByRole("textbox", { name: "Changes" }), "Stream big exports{Control>}{Enter}{/Control}");
    expect(transport.callsTo("request_changes")).toEqual([
      { method: "request_changes", params: { orchestration_id: "o1", summary_id: "r1", feedback: "Stream big exports" } },
    ]);
  });

  it("steps back to the board, and Review in Needs you opens it again", async () => {
    const { user } = open();
    await user.click(await screen.findByRole("button", { name: "Back to the board" }));
    expect(screen.queryByRole("heading", { name: "The leader's summary" })).toBeNull();
    const needs = screen.getByRole("region", { name: "Needs you" });
    expect(needs).toHaveTextContent("Result to approve");
    await user.click(within(needs).getByRole("button", { name: "Review" }));
    expect(await screen.findByRole("heading", { name: "The leader's summary" })).toBeInTheDocument();
  });

  it("reads a summary stored before verdicts as the leader's recommendation", async () => {
    open(serve(round1({ body: { ...round1().body, verdict: null } })));
    expect(await screen.findByText("The leader's recommendation")).toBeInTheDocument();
  });
});
