import { screen, within } from "@testing-library/react";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { OrchestrationDetail } from "../../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { ReviewSummaryView } from "../../bindings/ReviewSummaryView";
import { OrchestrationPage } from "../../pages/OrchestrationPage";
import { changeDiff, textDiff } from "../../test/diffFixtures";
import { applyPreview, check, emptyLeaderDetail, leaderWorker, reviewSummary, subtask, summary, worker, zeroUsage } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { readyTransport, renderWithStore } from "../../test/render";

beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
});
beforeEach(() => {
  mockLayout({ viewport: 160, row: 16 });
});

/** The summary's own buttons: the header also offers Apply to my folder. */
const inSummary = () => within(screen.getByRole("region", { name: "The leader's summary" }));

const GOAL = "Add a CSV export to the sales report";

function awaiting(overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary {
  return summary("o1", {
    goal: GOAL,
    mode: "leader",
    stage: "awaiting_review",
    orchestration_branch: "briareu/add-csv-export-1a2b3c4d",
    leader: { worker_id: "lw", provider: "claude_code", model: "opus", state: "idle", usage: zeroUsage, usage_final: false, cost_usd: null, cost_final: false },
    needs_user: { plan_version: null, questions: [], review: "r1", leader_action: null, notices: 0 },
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
      { path: "src/server/report-query.ts", old_path: "src/server/sales-query.ts", status: "renamed", added: 4, removed: 0 },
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
    workers: [leaderWorker("lw", "o1"), worker("w2", "o1", { state: "succeeded", changed_files: [{ path: "src/server/csv.ts", status: "added" }] })],
    ...emptyLeaderDetail,
    subtasks: [subtask("s1"), subtask("s2", { status: "accepted", accepted: { worker_id: "w2", at: 3_000, commit: "abc1234" } })],
    checks: [finished],
    summaries: [review],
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
    expect(screen.getByText("Ready to apply")).toBeInTheDocument();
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
    expect(await screen.findByText("Not ready to apply")).toBeInTheDocument();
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
    expect(screen.getByText("Changed 4 files")).toBeInTheDocument();
    expect(screen.getByText("+86")).toBeInTheDocument();
    expect(screen.getByText("+31 -4")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^added src\/server\/csv\.ts \+86$/ })).toBeInTheDocument();
    // A binary file has no counts.
    expect(screen.getByRole("button", { name: /^added logo\.png$/ })).toBeInTheDocument();
    // A renamed file says so in words, with both paths.
    const renamed = screen.getByRole("button", { name: /Renamed from src\/server\/sales-query\.ts to src\/server\/report-query\.ts/ });
    expect(renamed).toHaveTextContent("R");
    expect(within(renamed).getByTitle("src/server/sales-query.ts")).toBeInTheDocument();
  });

  it("makes hidden and bidirectional characters in paths visible, in the row and in the spoken sentence", async () => {
    const review = round1({
      changed_files: [{ path: "src/a\u202Eb.ts", old_path: "src/old\u200B.ts", status: "renamed", added: 1, removed: 0 }],
    });
    open(serve(review));
    await screen.findByRole("heading", { name: "The leader's summary" });
    const row = screen.getByRole("button", { name: /Renamed from/ });
    expect(row).toHaveAccessibleName(expect.stringContaining("src/a<U+202E>b.ts"));
    expect(row).toHaveAccessibleName(expect.stringContaining("src/old<U+200B>.ts"));
    expect(row.textContent).not.toContain("\u202E");
    expect(within(row).getByTitle("src/a<U+202E>b.ts")).toBeInTheDocument();
  });

  it("offers View changes only on subtasks with an accepted attempt, and reads that worker's result", async () => {
    const transport = serve().on("get_change_diff", changeDiff(textDiff("src/server/csv.ts")));
    const { user } = open(transport);
    await screen.findByRole("heading", { name: "The leader's summary" });
    expect(screen.getAllByRole("button", { name: /^View changes of / })).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "View changes of s2 CSV formatter" }));
    const dialog = await screen.findByRole("dialog", { name: "Changes of s2 CSV formatter" });
    expect(within(dialog).getAllByRole("option")).toHaveLength(1);
    await user.click(within(dialog).getByRole("option", { name: /src\/server\/csv\.ts/ }));
    await expect.poll(() => transport.callsTo("get_change_diff").length).toBe(1);
    expect(transport.callsTo("get_change_diff")[0]).toMatchObject({ params: { orchestration_id: "o1", source: { kind: "worker", worker_id: "w2" }, path: "src/server/csv.ts" } });
  });

  it("opens a file of the branch in the changes dialog, selected, on the branch of this summary", async () => {
    const transport = serve().on("get_change_diff", changeDiff(textDiff("src/server/report-query.ts")));
    const { user } = open(transport);
    await screen.findByRole("heading", { name: "The leader's summary" });
    await user.click(screen.getByRole("button", { name: /Renamed from src\/server\/sales-query\.ts/ }));
    const dialog = await screen.findByRole("dialog", { name: "Files changed on the branch" });
    expect(within(dialog).getByRole("option", { selected: true })).toHaveTextContent("src/server/report-query.ts");
    await expect.poll(() => transport.callsTo("get_change_diff").length).toBeGreaterThan(0);
    expect(transport.callsTo("get_change_diff")[0]).toMatchObject({ params: { source: { kind: "branch", summary_id: "r1" }, path: "src/server/report-query.ts" } });
  });

  it("makes Apply to my folder the primary action while work is pending, and Approve still works", async () => {
    const pending = awaiting({ apply: { pending_subtasks: 2, pending_results: 0, in_flight: false, last: null, undoable_apply_id: null } });
    const transport = serve(round1(), pending).on("preview_apply", applyPreview());
    const { user } = open(transport);
    expect(await screen.findByText("Nothing is committed. Apply brings 2 subtasks to your folder as uncommitted changes.")).toBeInTheDocument();
    expect(screen.getByText("Approving keeps the branch and cleans up the workers. You can still apply afterwards.")).toBeInTheDocument();
    const apply = inSummary().getByRole("button", { name: "Apply to my folder" });
    expect(apply).toHaveAttribute("data-variant", "primary");
    expect(screen.getByRole("button", { name: "Approve result" })).toHaveAttribute("data-variant", "secondary");
    await user.click(apply);
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("offers no Apply when nothing is pending, and Approve is then the primary action", async () => {
    open();
    await screen.findByRole("heading", { name: "The leader's summary" });
    expect(inSummary().queryByRole("button", { name: "Apply to my folder" })).toBeNull();
    expect(screen.getByRole("button", { name: "Approve result" })).toHaveAttribute("data-variant", "primary");
    expect(screen.getByText("Nothing is committed. Approving keeps the branch and cleans up the workers.")).toBeInTheDocument();
  });

  it("disables Apply while an apply runs", async () => {
    open(serve(round1(), awaiting({ apply: { pending_subtasks: 1, pending_results: 0, in_flight: true, last: null, undoable_apply_id: null } })));
    await screen.findByRole("heading", { name: "The leader's summary" });
    expect(inSummary().getByRole("button", { name: "Apply to my folder" })).toBeDisabled();
  });

  it("approves the result", async () => {
    const transport = serve().on("approve_result", {
      cursor: 6,
      summary: awaiting({ stage: "completed", needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 } }),
      tasks: [],
      workers: [],
      ...emptyLeaderDetail,
      summaries: [round1({ state: "approved", decided_at: 6_000 })],
    });
    const { user } = open(transport);
    await user.click(await screen.findByRole("button", { name: "Approve result" }));
    expect(transport.callsTo("approve_result")).toEqual([{ method: "approve_result", params: { orchestration_id: "o1", summary_id: "r1" } }]);
  });

  it("asks for changes through a dialog that needs words, and sends them with Ctrl+Enter", async () => {
    const transport = serve().on("request_changes", {
      cursor: 6,
      summary: awaiting({ stage: "planning", needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 } }),
      tasks: [],
      workers: [],
      ...emptyLeaderDetail,
      summaries: [round1({ state: "changes_requested", feedback: "Stream big exports" })],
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
