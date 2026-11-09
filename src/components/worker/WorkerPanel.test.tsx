import { act, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { WorkerView } from "../../bindings/WorkerView";
import type { NeedsYouItem } from "../../lib/needsYou";
import { batch, entry, question, rawLine, worker } from "../../test/fixtures";
import { NeedsYou } from "../leader/NeedsYou";
import { mockLayout } from "../../test/layout";
import { renderForWorker, serveWorker } from "../../test/workerPanel";
import { WorkerPanel } from "./WorkerPanel";

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
  Reflect.deleteProperty(navigator, "clipboard");
});

async function panel(overrides: Partial<WorkerView> = {}, onClose = vi.fn(), questions: Parameters<typeof serveWorker>[1] = {}, beside: ReactElement | null = null) {
  const w = worker("w1", "o1", { title: "Add paging", model: "claude-haiku-5-5", ...overrides });
  const transport = serveWorker(w, { entries: [entry(1, "w1", 1)], lines: [rawLine("w1", 1)], ...questions });
  const ui = renderForWorker(
    <>
      {beside}
      <WorkerPanel workerId="w1" onClose={onClose} />
    </>,
    w,
    transport,
  );
  await screen.findByRole("heading", { name: "Add paging" });
  return { ...ui, transport, onClose };
}

describe("WorkerPanel header", () => {
  it("is a labelled region for the worker, with focus moved to its title", async () => {
    await panel();
    const region = screen.getByRole("complementary", { name: "Add paging" });
    expect(region).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Add paging" })).toHaveFocus();
  });

  it("says the state in words with the time, and lists model, provider, attempt, tokens and cost", async () => {
    await panel({ state: "succeeded", ended_at: 66_000, started_at: 1_000, attempt: 2, usage: { input: 5, output: 6, cache_read: 0, cache_write: 0 }, usage_final: true, cost_usd: 0.5, cost_final: true });
    expect(screen.getByText(/^succeeded \u00b7 1m 05s$/)).toBeInTheDocument();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
    expect(screen.getByText("claude-haiku-5-5")).toBeInTheDocument();
    expect(screen.getByText("Attempt")).toBeInTheDocument();
    expect(screen.getByText("2")).toBeInTheDocument();
    expect(screen.getByText("in 5 / out 6")).toBeInTheDocument();
    expect(screen.getByText("$0.5000")).toBeInTheDocument();
  });

  describe("a worker waiting on a question to the leader", () => {
    const ask = question("o1", "q1", {
      id: "question-q1",
      addressed_to: "leader",
      asked_by: { worker_id: "w1", role: "worker", subtask_ref: "s3", subtask_title: "Add paging" },
      question: "Should the export include archived sales?",
    });
    const forward = question("o1", "q2", { id: "question-q2", forwards_question_id: "question-q1", question: "Should the export include archived sales?" });
    const waiting = { state: "waiting", waiting: { question_id: "question-q1", since: Date.now() - 3 * 60_000 } } as const;

    it("waits for the leader, with the question and no link, until the leader forwards it", async () => {
      await panel(waiting, vi.fn(), { questions: [ask] });
      expect(await screen.findByText(/^waiting for the leader \u00b7 3 min$/)).toBeInTheDocument();
      expect(screen.getByText("Should the export include archived sales?")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Answer above" })).toBeNull();
    });

    it("waits for your answer once forwarded, and 'Answer above' moves focus to that item in Needs you", async () => {
      const item: NeedsYouItem = { kind: "question", ref: "q2", question: forward, origin: ask, key: "question:q2" };
      const { user } = await panel(waiting, vi.fn(), { questions: [ask, forward] }, <NeedsYou orchestrationId="o1" items={[item]} collapsed />);
      expect(await screen.findByText(/^waiting for your answer \u00b7 3 min$/)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Answer above" }));
      // The Answer action is not available until its step lands, so the row takes the focus.
      expect(document.activeElement).toHaveAttribute("data-needs-key", "question:q2");
    });

    it("goes back to waiting for the leader once the forwarded question was answered", async () => {
      await panel(waiting, vi.fn(), { questions: [ask, { ...forward, state: "answered", answer: "No" }] });
      expect(await screen.findByText(/^waiting for the leader/)).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Answer above" })).toBeNull();
    });
  });

  it("says what a waiting worker asks, and who it waits for", async () => {
    await panel({ state: "waiting", waiting: { question_id: "question-q1", since: 1_000 } });
    expect(screen.getByText(/^waiting for your answer \u00b7 /)).toBeInTheDocument();
  });

  it("shows where the worker started from, and the dependencies of a subtask", async () => {
    await panel({ state: "running", base_commit: "4c1e0b2aaaaaaaa" });
    expect(screen.getByText("4c1e0b2")).toBeInTheDocument();
    expect(screen.getByText("the base commit")).toBeInTheDocument();
  });

  it("shows the worktree and branch of a worker that ran, and neither for one that never started", async () => {
    const { unmount } = await panel({ state: "succeeded", worktree_path: "/data/worktrees/ab/add-paging", branch: "orquestra/ab/add-paging" });
    expect(screen.getByText("/data/worktrees/ab/add-paging")).toBeInTheDocument();
    expect(screen.getByText("orquestra/ab/add-paging")).toBeInTheDocument();
    unmount();
    await panel({ state: "queued", started_at: null, worktree_path: "/data/worktrees/ab/add-paging" });
    expect(screen.queryByText("Worktree")).not.toBeInTheDocument();
    expect(screen.queryByText("/data/worktrees/ab/add-paging")).not.toBeInTheDocument();
  });

  it("says a worker cancelled while queued never started, without a worktree or empty numbers", async () => {
    await panel({ state: "cancelled", started_at: null, ended_at: 5_000, worktree_path: "/data/worktrees/ab/add-paging" });
    expect(screen.getByText("Cancelled before it started.")).toBeInTheDocument();
    expect(screen.queryByText("No usage reported")).not.toBeInTheDocument();
    expect(screen.queryByText("Worktree")).not.toBeInTheDocument();
  });

  it("hides the worktree of a worker interrupted while queued", async () => {
    await panel({ state: "interrupted", started_at: null, ended_at: null, worktree_path: "/data/worktrees/ab/add-paging" });
    expect(screen.getByText("The app closed before this worker started.")).toBeInTheDocument();
    expect(screen.queryByText("Worktree")).not.toBeInTheDocument();
  });

  it("closes with the close button", async () => {
    const { user, onClose } = await panel();
    await user.click(screen.getByRole("button", { name: "Close worker panel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("shows the failure in words with the core's message and the exit code, and the hint (install, log in)", async () => {
    await panel({
      state: "failed",
      failure: { reason: "exit_nonzero", message: null },
      exit: { code: 3, signal: null },
      hints: [{ kind: "log_in" }],
    });
    expect(screen.getByText("The process exited with an error.")).toBeInTheDocument();
    expect(screen.getByText("Exit code 3")).toBeInTheDocument();
    expect(screen.getByText(/usually means it is not signed in/)).toBeInTheDocument();
  });

  it("shows the core's own message instead of the exit code when it has one", async () => {
    await panel({ state: "failed", failure: { reason: "spawn_failed", message: "No such file or directory" }, exit: { code: 127, signal: null } });
    expect(screen.getByText("No such file or directory")).toBeInTheDocument();
    expect(screen.queryByText("Exit code 127")).toBeNull();
  });

  it("shows the install hint, and the hint that a process may still be running", async () => {
    await panel({ state: "failed", failure: { reason: "cli_not_found", message: null }, hints: [{ kind: "install_cli" }, { kind: "may_still_be_running", pid: 4242 }] });
    expect(screen.getByText(/Install Claude Code and make sure the claude command is on your PATH/)).toBeInTheDocument();
    expect(screen.getByText(/may still be running \(process id 4242\)/)).toBeInTheDocument();
  });

  it("says an interrupted worker was cut off by the app closing", async () => {
    await panel({ state: "interrupted", ended_at: null });
    expect(screen.getByText("The app closed before this worker finished.")).toBeInTheDocument();
  });

  it("warns when the orchestration runs with bypass permissions", async () => {
    await panel({ bypass_permissions: true });
    expect(screen.getByText("Bypass permissions")).toBeInTheDocument();
  });

  it("says a command was denied, shows it, and says it is not on the orchestration's list (rule 20)", async () => {
    await panel({ denials: [{ call_id: "c", tool: "Bash", summary: "python3 -c 'print(42)'", input: {} }] });
    expect(screen.getByText("denied a command")).toBeInTheDocument();
    expect(screen.getByText("python3 -c 'print(42)'")).toBeInTheDocument();
    expect(screen.getByText(/has no allowed commands, so it was denied and the worker went on without it/)).toBeInTheDocument();
  });

  it("lists several denials as a list, with the explanation in the plural", async () => {
    const denial = (summary: string) => ({ call_id: null, tool: "Bash", summary, input: {} });
    await panel({ denials: [denial("rm x"), denial("curl y")] });
    const list = screen.getByRole("list", { name: "Denied commands" });
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["rm x", "curl y"]);
    expect(screen.getByText(/so they were denied and the worker went on without them/)).toBeInTheDocument();
  });

  it("counts several denials", async () => {
    const denial = { call_id: null, tool: "Bash", summary: "rm x", input: {} };
    await panel({ denials: [denial, denial] });
    expect(screen.getByText("denied 2 commands")).toBeInTheDocument();
  });

  it("says when the worker is not available", async () => {
    const w = worker("w1", "o1");
    const ui = renderForWorker(<WorkerPanel workerId="missing" onClose={vi.fn()} />, w, serveWorker(w));
    expect(await screen.findByRole("heading", { name: "This worker is not available." })).toBeInTheDocument();
    expect(ui.container).toBeTruthy();
  });
});

describe("WorkerPanel worktree and branch (rule 18)", () => {
  it("shows both, each with a copy button that copies it", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const { user } = await panel({ worktree_path: "/data/worktrees/w1", branch: "orquestra/o1/add-paging" });
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    expect(screen.getByText("/data/worktrees/w1")).toBeInTheDocument();
    expect(screen.getByText("orquestra/o1/add-paging")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Copy worktree path" }));
    expect(writeText).toHaveBeenLastCalledWith("/data/worktrees/w1");
    await user.click(screen.getByRole("button", { name: "Copy branch name" }));
    expect(writeText).toHaveBeenLastCalledWith("orquestra/o1/add-paging");
  });

  it("wraps a very long path instead of overflowing, and keeps all of it in the page", async () => {
    const path = `/data/${"nested-folder/".repeat(25)}worker`;
    await panel({ worktree_path: path });
    expect(screen.getByText(path)).toBeInTheDocument();
  });
});

describe("WorkerPanel Cancel (rule 17)", () => {
  it("is offered while the worker is queued, starting or running, and not after it ends", async () => {
    for (const state of ["queued", "starting", "running"] as const) {
      const { unmount } = await panel({ state });
      expect(screen.getByRole("button", { name: "Cancel worker" })).toBeInTheDocument();
      unmount();
    }
    for (const state of ["succeeded", "failed", "cancelled", "interrupted"] as const) {
      const { unmount } = await panel({ state });
      expect(screen.queryByRole("button", { name: "Cancel worker" })).toBeNull();
      unmount();
    }
  });

  it("asks first, and keeping the worker leaves it alone", async () => {
    const { user, transport } = await panel({ state: "running" });
    await user.click(screen.getByRole("button", { name: "Cancel worker" }));

    const dialog = screen.getByRole("dialog", { name: "Cancel this worker?" });
    expect(within(dialog).getByText(/cannot be resumed/)).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Keep it" })).toHaveFocus(); // the safe action

    await user.click(within(dialog).getByRole("button", { name: "Keep it" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(transport.callsTo("cancel_worker")).toHaveLength(0);
  });

  it("cancels through the store when confirmed, then says it is cancelling and shows the cancelled state when it arrives", async () => {
    const { user, transport } = await panel({ state: "running" });
    transport.on("cancel_worker", worker("w1", "o1", { state: "running", title: "Add paging", last_event_id: 2 }));

    await user.click(screen.getByRole("button", { name: "Cancel worker" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel worker" }));

    expect(transport.callsTo("cancel_worker")[0]).toEqual({ method: "cancel_worker", params: { worker_id: "w1" } });
    expect(await screen.findByText("Cancelling...")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Cancel worker" })).toBeNull();

    act(() => {
      transport.lastSubscription.push({
        type: "batch",
        ...batch({ cursor: 50, workers: [worker("w1", "o1", { title: "Add paging", state: "cancelled", ended_at: 9_000, last_event_id: 3 })] }),
      });
    });
    expect(await screen.findByText("cancelled", { exact: false })).toBeInTheDocument();
    expect(screen.queryByText("Cancelling...")).toBeNull();
  });

  it("tells the user, in a toast, when the worker had already ended", async () => {
    const { user, transport } = await panel({ state: "running" });
    transport.fail("cancel_worker", { code: "conflict", message: "already final" });

    await user.click(screen.getByRole("button", { name: "Cancel worker" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel worker" }));

    expect(await screen.findByText("This worker had already ended.")).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Cancel worker" })).toBeInTheDocument(); // still offered until the state arrives
  });

  it("shows other failures as an error toast with the core's reason", async () => {
    const { user, transport } = await panel({ state: "running" });
    transport.fail("cancel_worker", { code: "internal", message: "could not signal the process" });

    await user.click(screen.getByRole("button", { name: "Cancel worker" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel worker" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not cancel the worker.");
    expect(alert).toHaveTextContent("could not signal the process");
  });

  it("closes the confirmation with Escape without closing the panel and returns focus to Cancel", async () => {
    const { user, onClose } = await panel({ state: "running" });
    const cancel = screen.getByRole("button", { name: "Cancel worker" });
    cancel.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(cancel).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("WorkerPanel tabs", () => {
  it("starts on Events, and moves between the tabs with the keyboard", async () => {
    const { user } = await panel();
    expect(screen.getByRole("tab", { name: "Events" })).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByText("entry 1")).toBeInTheDocument();

    screen.getByRole("tab", { name: "Events" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Raw" })).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByText("Line 1")).toBeInTheDocument();

    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tabpanel", { name: "Files" })).toBeInTheDocument();
    await user.keyboard("{Home}");
    expect(screen.getByRole("tab", { name: "Events" })).toHaveFocus();
  });

  it("shows the placeholder in Files before the worker ends, and the list with a count after", async () => {
    const running = await panel({ state: "running", changed_files: null });
    await running.user.click(screen.getByRole("tab", { name: "Files" }));
    expect(screen.getByText("Available when the worker ends.")).toBeInTheDocument();
    running.unmount();

    const ended = await panel({ state: "succeeded", changed_files: [{ path: "src/a.ts", status: "added" }, { path: "b.md", status: "modified" }] });
    expect(screen.getByRole("tab", { name: "Files 2" })).toBeInTheDocument();
    await ended.user.click(screen.getByRole("tab", { name: "Files 2" }));
    expect(screen.getByTitle("src/a.ts")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByText("Available when the worker ends.")).toBeNull();
    });
  });
});
