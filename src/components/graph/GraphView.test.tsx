import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { OrchestrationDetail } from "../../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { OrchestrationPage } from "../../pages/OrchestrationPage";
import { leaderWorker, planSubtask, planVersion, question, subtask, summary, worker, zeroUsage } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";

const running = (overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary =>
  summary("o1", {
    goal: "Add a CSV export",
    mode: "leader",
    stage: "running",
    orchestration_branch: "briareu/add-csv-1a2b3c4d",
    leader: { worker_id: "lw", provider: "claude_code", model: "claude-opus-5-5", state: "idle", usage: zeroUsage, usage_final: false, cost_usd: 0.22, cost_final: false },
    needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 },
    ...overrides,
  });

/** running.html's story: s1 accepted, s2 running, s3 waiting on s1, s4 blocked by s3. */
function detail(overrides: Partial<OrchestrationDetail> = {}): OrchestrationDetail {
  return {
    cursor: 5,
    summary: running(),
    tasks: [],
    workers: [
      leaderWorker("lw", "o1", { model: "claude-opus-5-5", cost_usd: 0.22 }),
      worker("w1", "o1", { task_id: "task-s1", title: "Export endpoint", state: "succeeded", position: 0 }),
      worker("w2", "o1", { task_id: "task-s2", title: "CSV formatter", state: "running", position: 1 }),
      worker("w3", "o1", { task_id: "task-s3", title: "Export button", state: "waiting", position: 2, waiting: { question_id: "question-q1", since: 1_000 } }),
    ],
    subtasks: [
      subtask("s1", { title: "Export endpoint", status: "accepted", latest_worker_id: "w1", accepted: { worker_id: "w1", at: 5, commit: "4c1e0b2aaaa" } }),
      subtask("s2", { title: "CSV formatter", status: "active", latest_worker_id: "w2" }),
      subtask("s3", { title: "Export button", status: "active", latest_worker_id: "w3", dependsOn: ["s1"] }),
      subtask("s4", { title: "Endpoint tests", status: "planned", blocked_by: ["s3"], dependsOn: ["s3"] }),
    ],
    plans: [planVersion("o1", 1, [planSubtask("s1")], { status: "approved" })],
    questions: [
      question("o1", "q1", {
        addressed_to: "leader",
        asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
      }),
    ],
    checks: [],
    summaries: [],
    leader_messages: [],
    applies: [],
    notices: [],
    ...overrides,
  };
}

function open(served: OrchestrationDetail = detail()) {
  const transport = readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [served.summary] })
    .on("get_orchestration", served)
    .on("get_worker_log", { entries: [], last_seq: 0, more: false })
    .on("get_raw_lines", { lines: [], more: false });
  const rendered = renderWithStore(<OrchestrationPage id="o1" />, transport);
  rendered.store.selectView({ kind: "orchestration", id: "o1" });
  return rendered;
}

const graph = () => screen.findByRole("group", { name: "Delegation graph" });

describe("the delegation graph", () => {
  it("is the first view: the leader, then the subtasks in column order, as Tab reaches them", async () => {
    open();
    const drawn = await graph();
    const buttons = within(drawn).getAllByRole("button").map((button) => button.getAttribute("aria-label"));
    expect(buttons).toEqual([
      "Leader, idle",
      expect.stringMatching(/^s1 Export endpoint, /),
      expect.stringMatching(/^s2 CSV formatter, /),
      expect.stringMatching(/^s3 Export button, /),
    ]);
    // s4 has no worker yet: drawn, nothing to inspect.
    expect(within(drawn).getByText("Endpoint tests")).toBeInTheDocument();
    expect(within(drawn).getByText("blocked by s3")).toBeInTheDocument();
  });

  it("shows the leader's CLI, model, state and cost", async () => {
    open();
    const leader = within(await graph()).getByRole("button", { name: "Leader, idle" });
    expect(leader).toHaveTextContent("claude code");
    expect(leader).toHaveTextContent("opus-5-5");
    expect(leader).toHaveTextContent("$0.22");
  });

  it("draws dashed edges from the leader to the subtasks without dependencies and arrows for dependencies", async () => {
    open();
    const drawn = await graph();
    const edges = [...drawn.querySelectorAll<SVGPathElement>("[data-edge]")].map((edge) => [edge.dataset["edge"], edge.hasAttribute("marker-end")]);
    expect(edges).toEqual(
      expect.arrayContaining([
        ["leader->s1", false],
        ["leader->s2", false],
        ["s1->s3", true],
        ["s3->s4", true],
      ]),
    );
    expect(edges).toHaveLength(4);
  });

  it("places dependents in later columns, rows in plan order", async () => {
    open();
    const drawn = await graph();
    const left = (name: RegExp) => Number.parseFloat(within(drawn).getByRole("button", { name }).style.left);
    const top = (name: RegExp) => Number.parseFloat(within(drawn).getByRole("button", { name }).style.top);
    expect(left(/^s1 /)).toBe(left(/^s2 /));
    expect(left(/^s3 /)).toBeGreaterThan(left(/^s1 /));
    expect(top(/^s2 /)).toBeGreaterThan(top(/^s1 /));
  });

  it("counts the subtasks by state at the end of the tabs", async () => {
    open();
    await graph();
    expect(screen.getByRole("navigation", { name: "Views" })).toHaveTextContent("1 accepted \u00b7 1 running \u00b7 1 waiting \u00b7 1 blocked");
  });

  it("opens a node's inspector, and the leader's, which has no files and no Cancel", async () => {
    const { user } = open();
    const drawn = await graph();
    await user.click(within(drawn).getByRole("button", { name: /^s2 CSV formatter/ }));
    expect(await screen.findByRole("complementary", { name: "CSV formatter" })).toBeInTheDocument();
    expect(within(drawn).getByRole("button", { name: /^s2 CSV formatter/ })).toHaveAttribute("aria-pressed", "true");

    await user.click(within(drawn).getByRole("button", { name: "Leader, idle" }));
    const inspector = await screen.findByRole("complementary", { name: "Leader" });
    expect(within(inspector).getByRole("tab", { name: "Events" })).toBeInTheDocument();
    expect(within(inspector).queryByRole("tab", { name: /^Files/ })).toBeNull();
    expect(within(inspector).queryByRole("button", { name: /Cancel/ })).toBeNull();
    expect(within(inspector).getByText("Runs")).toBeInTheDocument();
  });

  it("draws the pending plan greyed, with nothing to open, before the first approval", async () => {
    const pending = planVersion("o1", 1, [planSubtask("s1", { title: "Export endpoint" }), planSubtask("s2", { title: "CSV formatter", depends_on: ["s1"] })]);
    const waiting = running({ stage: "awaiting_approval", needs_user: { plan_version: 1, questions: [], review: null, leader_action: null, notices: 0 } });
    const { user } = open(detail({ summary: waiting, subtasks: [], workers: [leaderWorker("lw", "o1")], plans: [pending], questions: [] }));
    // The first plan fills the main area; stepping away shows the views.
    await user.click(await screen.findByRole("button", { name: "Back to the board" }));
    await user.click(screen.getByRole("button", { name: "Graph" }));
    const drawn = await graph();
    expect(within(drawn).getByText("Export endpoint")).toBeInTheDocument();
    expect(within(drawn).getByText("CSV formatter")).toBeInTheDocument();
    expect(within(drawn).getAllByRole("button").map((button) => button.getAttribute("aria-label"))).toEqual(["Leader, idle"]);
    expect(drawn).toHaveTextContent("The plan waiting for your approval, drawn until you approve it.");
  });

  it("says there are no subtasks before any plan", async () => {
    const planning = running({ stage: "planning" });
    open(detail({ summary: planning, subtasks: [], plans: [], questions: [], workers: [leaderWorker("lw", "o1")] }));
    expect(await screen.findByText("No subtasks yet.")).toBeInTheDocument();
  });
});
