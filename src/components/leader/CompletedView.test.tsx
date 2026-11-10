import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { MergeStatus } from "../../bindings/MergeStatus";
import type { OrchestrationDetail } from "../../bindings/OrchestrationDetail";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { OrchestrationPage } from "../../pages/OrchestrationPage";
import { leaderWorker, reviewSummary, summary, zeroUsage } from "../../test/fixtures";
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

const blocked = (blocker: MergeStatus["blocker"]): MergeStatus => ({
  target_branch: "main",
  orchestration_branch: BRANCH,
  available: false,
  blocker,
  merged_at: null,
  merge_commit: null,
});
const available: MergeStatus = { ...blocked(null), available: true };

function serve(orchestration: OrchestrationSummary = completed(), merge: MergeStatus = available) {
  const detail: OrchestrationDetail = {
    cursor: 5,
    summary: orchestration,
    tasks: [],
    workers: [leaderWorker("lw", "o1", { state: "succeeded" })],
    subtasks: [],
    plans: [],
    questions: [],
    checks: [],
    summaries: [reviewSummary("o1", "r1", 1, { state: "approved", created_at: Date.now() - 4 * 60_000, decided_at: Date.now() - 2 * 60_000 })],
    leader_messages: [],
  };
  return readyTransport()
    .on("list_orchestrations", { cursor: 1, items: [orchestration] })
    .on("get_orchestration", detail)
    .on("get_merge_status", merge)
    .on("get_worker_log", { entries: [], last_seq: 0, more: false });
}

function open(transport = serve()) {
  const rendered = renderWithStore(<OrchestrationPage id="o1" />, transport);
  rendered.store.selectView({ kind: "orchestration", id: "o1" });
  return rendered;
}

describe("a completed leader orchestration", () => {
  it("says what the approval cleaned up", async () => {
    open();
    expect(
      await screen.findByText("You approved the result 2 min ago. The 2 worker worktrees and branches were removed; the orchestration branch keeps all the work."),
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

  it("merges into the branch it started on", async () => {
    const transport = serve().on("merge_into_base", { merged: true, commit: "e71b5f0aaaa", blocker: null, conflicts: null });
    const { user } = open(transport);
    const merge = await screen.findByRole("button", { name: "Merge into main" });
    await expect.poll(() => merge.hasAttribute("disabled")).toBe(false);
    await user.click(merge);
    expect(transport.callsTo("merge_into_base")).toEqual([{ method: "merge_into_base", params: { orchestration_id: "o1" } }]);
  });

  it("says why the merge is not available, disables it and checks again", async () => {
    const transport = serve(completed(), blocked({ kind: "dirty_tree", count: 2, paths: ["src/app.ts", "notes.md"] }));
    const { user } = open(transport);
    expect(await screen.findByText("main has 2 uncommitted changes")).toBeInTheDocument();
    expect(screen.getByText((_, element) => element?.tagName === "P" && element.textContent === "src/app.ts\u2004\u00b7\u2004notes.md")).toBeInTheDocument();
    expect(screen.getByText("Commit or stash them, then check again. Nothing was changed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Merge into main" })).toBeDisabled();
    const before = transport.callsTo("get_merge_status").length;
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await expect.poll(() => transport.callsTo("get_merge_status").length).toBeGreaterThan(before);
  });

  it("shows conflicts found while merging, and that nothing was merged", async () => {
    const transport = serve().on("merge_into_base", { merged: false, commit: null, blocker: null, conflicts: ["src/a.ts"] });
    const { user } = open(transport);
    const merge = await screen.findByRole("button", { name: "Merge into main" });
    await expect.poll(() => merge.hasAttribute("disabled")).toBe(false);
    await user.click(merge);
    expect(await screen.findByText("The merge into main stopped on conflicts")).toBeInTheDocument();
    expect(screen.getByText("src/a.ts")).toBeInTheDocument();
  });

  it("says it is merged, and drops the command to do it by hand", async () => {
    open(serve(completed({ merge: { commit: "e71b5f0aaaa", at: Date.now() } })));
    expect(await screen.findByText("Merged into main as e71b5f0.")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Or do it yourself" })).toBeNull();
  });

  it("offers the command to merge by hand", async () => {
    open();
    const hand = (await screen.findByRole("heading", { name: "Or do it yourself" })).parentElement as HTMLElement;
    expect(within(hand).getByText(`git merge ${BRANCH}`)).toBeInTheDocument();
    expect(within(hand).getByRole("button", { name: "Copy the command" })).toHaveTextContent("Copy");
  });

  it("offers no merge after a detached start", async () => {
    open(serve(completed({ base_ref: null })));
    expect(await screen.findByText("The orchestration started on a detached HEAD, so there is no branch to merge into.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Merge into/ })).toBeNull();
  });

  it("lists what happened, oldest first", async () => {
    open();
    const happened = (await screen.findByRole("heading", { name: "What happened" })).parentElement as HTMLElement;
    const lines = within(happened).getAllByRole("listitem").map((item) => item.lastElementChild?.textContent);
    expect(lines).toEqual(["Leader sent the summary", "You approved the result"]);
  });
});
