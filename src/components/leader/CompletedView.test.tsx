import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { ApplyView } from "../../bindings/ApplyView";
import type { OrchestrationDetail } from "../../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { OrchestrationPage } from "../../pages/OrchestrationPage";
import { applyPreview, applyView, emptyLeaderDetail, leaderWorker, reviewSummary, summary, zeroUsage } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";

const BRANCH = "briareu/add-csv-export-1a2b3c4d";

function completed(overrides: Partial<OrchestrationSummary> = {}): OrchestrationSummary {
  return summary("o1", {
    goal: "Add a CSV export to the sales report",
    mode: "leader",
    stage: "completed",
    state: "finished",
    base_ref: "main",
    orchestration_branch: BRANCH,
    leader: { worker_id: "lw", provider: "claude_code", model: "opus", state: "succeeded", usage: zeroUsage, usage_final: true, cost_usd: null, cost_final: true },
    cleanup: {
      removed_worktrees: ["/d/wt/s1", "/d/wt/s2", "/d/wt/_orchestration"],
      deleted_branches: ["briareu/1a2b3c4d/s1", "briareu/1a2b3c4d/s2"],
      errors: [],
    },
    ...overrides,
  });
}

function serve(orchestration: OrchestrationSummary = completed(), applies: ApplyView[] = []) {
  const detail: OrchestrationDetail = {
    cursor: 5,
    summary: orchestration,
    tasks: [],
    workers: [leaderWorker("lw", "o1", { state: "succeeded" })],
    ...emptyLeaderDetail,
    applies,
    summaries: [reviewSummary("o1", "r1", 1, { state: "approved", created_at: Date.now() - 4 * 60_000, decided_at: Date.now() - 2 * 60_000 })],
  };
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [orchestration] })
    .on("get_orchestration", detail)
    .on("get_worker_log", { entries: [], last_seq: 0, more: false });
}

const pendingWork = (count: number, inFlight = false): Partial<OrchestrationSummary> => ({
  apply: { pending_subtasks: count, pending_results: 0, in_flight: inFlight, last: null, undoable_apply_id: null },
});

function open(transport = serve()) {
  const rendered = renderWithStore(<OrchestrationPage id="o1" />, transport);
  rendered.store.selectView({ kind: "orchestration", id: "o1" });
  return rendered;
}

describe("a completed leader orchestration", () => {
  it("says what the approval cleaned up, and that nothing was committed", async () => {
    open();
    expect(
      await screen.findByText(
        "You approved the result 2 min ago. The 2 worker worktrees and branches were removed; the orchestration branch keeps all the work. Nothing was committed on main.",
      ),
    ).toBeInTheDocument();
  });

  it("says the clean-up still runs, and lists what it could not do", async () => {
    const { unmount } = open(serve(completed({ cleanup: null })));
    expect(await screen.findByText("Removing the worker worktrees and branches...")).toBeInTheDocument();
    unmount();
    open(serve(completed({ cleanup: { removed_worktrees: [], deleted_branches: ["b"], errors: [{ target: "/d/wt/s1", message: "busy" }] } })));
    expect(await screen.findByText("1 thing could not be cleaned up")).toBeInTheDocument();
    expect(screen.getByText("/d/wt/s1")).toBeInTheDocument();
  });

  it("offers no merge button", async () => {
    const transport = serve();
    open(transport);
    await screen.findByRole("heading", { name: "What happened" });
    expect(screen.queryByRole("button", { name: /^Merge into/ })).toBeNull();
  });

  it("offers Apply while work is pending, and opens the apply dialog", async () => {
    const transport = serve(completed(pendingWork(4))).on("preview_apply", applyPreview());
    const { user } = open(transport);
    const folder = (await screen.findByRole("heading", { name: "Your folder" })).parentElement as HTMLElement;
    expect(within(folder).getByText("4 accepted subtasks not applied")).toBeInTheDocument();
    expect(within(folder).getByText(/^Apply adds their files to \/repo as uncommitted changes/)).toBeInTheDocument();
    await user.click(within(folder).getByRole("button", { name: "Apply to my folder" }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(transport.callsTo("preview_apply")).toHaveLength(1);
  });

  it("disables Apply while an apply runs, and shows nothing about the folder when all is applied", async () => {
    const { unmount } = open(serve(completed(pendingWork(1, true))));
    const folder = (await screen.findByRole("heading", { name: "Your folder" })).parentElement as HTMLElement;
    expect(within(folder).getByRole("button", { name: "Apply to my folder" })).toBeDisabled();
    unmount();
    open();
    await screen.findByRole("heading", { name: "What happened" });
    expect(screen.queryByRole("heading", { name: "Your folder" })).toBeNull();
  });

  it("opens the orchestration folder and offers its path while the worktree exists", async () => {
    open(serve(completed({ ...pendingWork(1), orchestration_worktree: "/d/wt/_orchestration" })));
    const folder = (await screen.findByRole("heading", { name: "Your folder" })).parentElement as HTMLElement;
    expect(within(folder).getByRole("button", { name: "Open folder, the orchestration worktree" })).toBeInTheDocument();
    expect(within(folder).getByRole("button", { name: "Copy path of the orchestration worktree" })).toBeInTheDocument();
  });

  it("lists the applies, newest first, with Undo on the one that can be undone", async () => {
    const first = applyView("a1", "o1", {
      seq: 1,
      state: "undone",
      applied_at: 1_000,
      undone_at: 2_000,
      undoable: false,
      undo: { restored: ["src/form.ts"], left: [] },
      subtasks: [{ task_id: "task-s1", ref: "s1", title: "Export endpoint", accept_commit: "abc" }],
    });
    const second = applyView("a2", "o1", {
      seq: 2,
      applied_at: 3_000,
      subtasks: [{ task_id: "task-s2", ref: "s2", title: "CSV formatter", accept_commit: "def" }],
    });
    const transport = serve(completed(), [first, second]).on("undo_apply", { ...second, state: "undone", undone_at: 4_000, undoable: false, undo: { restored: ["src/form.ts"], left: [] } });
    const { user } = open(transport);
    const applies = (await screen.findByRole("heading", { name: "Applies" })).parentElement as HTMLElement;
    const rows = within(applies).getAllByRole("listitem");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("Applied 1 subtask to repo (main)");
    expect(rows[0]).toHaveTextContent("s2 CSV formatter, 1 file changed");
    expect(rows[1]).toHaveTextContent("Undid the apply of 1 subtask");
    expect(rows[1]).toHaveTextContent("1 file restored");
    expect(rows[2]).toHaveTextContent("s1 Export endpoint, 1 file changed");
    expect(rows[2]).toHaveTextContent(/undone \d\d:\d\d/);
    expect(within(rows[2] as HTMLElement).queryByRole("button")).toBeNull();
    await user.click(within(rows[0] as HTMLElement).getByRole("button", { name: "Undo" }));
    await expect.poll(() => transport.callsTo("undo_apply").length).toBe(1);
    expect(transport.callsTo("undo_apply")[0]).toMatchObject({ params: { orchestration_id: "o1", apply_id: "a2" } });
  });

  it("shows an apply that was rolled back without Undo", async () => {
    open(serve(completed(), [applyView("a1", "o1", { state: "rolled_back", undoable: false, applied_at: null })]));
    expect(await screen.findByText("The apply could not be done")).toBeInTheDocument();
    expect(screen.getByText(/Your folder was put back as it was\./)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("offers the command to merge by hand", async () => {
    open();
    const hand = (await screen.findByRole("heading", { name: "Or merge it yourself" })).parentElement as HTMLElement;
    expect(within(hand).getByText(`git merge ${BRANCH}`)).toBeInTheDocument();
    expect(within(hand).getByRole("button", { name: "Copy the command" })).toHaveTextContent("Copy");
  });

  it("shows the record of a merge made before Apply existed, read-only, and drops the command", async () => {
    open(serve(completed({ merge: { commit: "e71b5f0aaaa", at: Date.now() } })));
    const history = (await screen.findByRole("heading", { name: "History: merged before Apply existed" })).parentElement as HTMLElement;
    expect(within(history).getByText(/^Merged into main at \d\d:\d\d as e71b5f0$/)).toBeInTheDocument();
    expect(within(history).queryByRole("button")).toBeNull();
    expect(screen.queryByRole("heading", { name: "Or merge it yourself" })).toBeNull();
  });

  it("shows no merge record for an orchestration that was never merged", async () => {
    open();
    await screen.findByRole("heading", { name: "What happened" });
    expect(screen.queryByRole("heading", { name: "History: merged before Apply existed" })).toBeNull();
  });

  it("lists what happened, oldest first, with the applies and undos among the lines", async () => {
    const applied = applyView("a1", "o1", {
      applied_at: Date.now() - 180_000,
      undone_at: Date.now() - 150_000,
      state: "undone",
      undoable: false,
      undo: { restored: [], left: [] },
      subtasks: [{ task_id: "task-s1", ref: "s1", title: "Export endpoint", accept_commit: "abc" }],
    });
    open(serve(completed(), [applied]));
    const happened = (await screen.findByRole("heading", { name: "What happened" })).parentElement as HTMLElement;
    const lines = within(happened).getAllByRole("listitem").map((item) => item.lastElementChild?.textContent);
    expect(lines).toEqual(["Leader sent the summary", "You applied s1 to your folder", "You undid the apply of s1", "You approved the result"]);
  });
});
