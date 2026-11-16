import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import type { ApplyStatus } from "../../bindings/ApplyStatus";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { ApplyView } from "../../bindings/ApplyView";
import { applyView, noApply, summary } from "../../test/fixtures";
import { detail, readyTransport, renderWithStore } from "../../test/render";
import { ToastProvider } from "../../ui/Toast";
import { OrchestrationHeader } from "../board/OrchestrationHeader";
import { ApplyBar } from "./ApplyBar";

function bar(overrides: Partial<OrchestrationSummary> = {}, apply: Partial<ApplyStatus> = {}) {
  const handlers = { onApply: vi.fn(), onUndo: vi.fn(), onOpenFolder: vi.fn() };
  const user = userEvent.setup();
  render(
    <ToastProvider>
      <ApplyBar
        summary={summary("o1", {
          mode: "leader",
          state: "running",
          orchestration_worktree: "/data/o1",
          ...overrides,
          apply: { ...noApply, ...apply },
        })}
        undoing={false}
        {...handlers}
      />
    </ToastProvider>,
  );
  return { user, ...handlers };
}

describe("ApplyBar (the header's folder line)", () => {
  it("says how much accepted work is not in the folder and offers Apply to my folder, secondary during the run", async () => {
    const { user, onApply } = bar({}, { pending_subtasks: 2 });
    expect(screen.getByRole("group", { name: "Your folder" })).toHaveTextContent("2 accepted subtasks not applied");
    const apply = screen.getByRole("button", { name: "Apply to my folder" });
    expect(apply).toHaveAttribute("data-variant", "secondary");
    await user.click(apply);
    expect(onApply).toHaveBeenCalledTimes(1);
  });

  it("uses the singular for one subtask", () => {
    bar({}, { pending_subtasks: 1 });
    expect(screen.getByText("1 accepted subtask not applied")).toBeInTheDocument();
  });

  it("offers no Apply when nothing new was accepted, and says what the last apply was", () => {
    bar({}, { last: { id: "a1", seq: 1, state: "applied", subtasks: 1, files: 2, with_markers: 0, applied_at: 1_700_000_000_000, undone_at: null } });
    expect(screen.queryByRole("button", { name: "Apply to my folder" })).toBeNull();
    expect(screen.getByText(/1 subtask applied to your folder at \d\d:\d\d\. Nothing new to apply\./)).toBeInTheDocument();
  });

  it("says nothing was accepted before the first accept", () => {
    bar();
    expect(screen.getByText("Nothing accepted yet")).toBeInTheDocument();
  });

  it("disables Apply while an apply runs or when the repository is gone", () => {
    bar({}, { pending_subtasks: 1, in_flight: true });
    expect(screen.getByText("Applying to your folder")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply to my folder" })).toBeDisabled();
  });

  it("disables Apply when the repository is missing", () => {
    bar({ repo_missing: true }, { pending_subtasks: 1 });
    expect(screen.getByRole("button", { name: "Apply to my folder" })).toBeDisabled();
  });

  it("offers Undo last apply for the apply the core says is undoable, and only then", async () => {
    const { user, onUndo } = bar({}, { undoable_apply_id: "a7" });
    await user.click(screen.getByRole("button", { name: "Undo last apply" }));
    expect(onUndo).toHaveBeenCalledWith("a7");
  });

  it("shows no Undo when none is possible", () => {
    bar();
    expect(screen.queryByRole("button", { name: "Undo last apply" })).toBeNull();
  });

  it("opens the orchestration's folder and copies its path", async () => {
    const { user, onOpenFolder } = bar();
    await user.click(screen.getByRole("button", { name: "Open folder, the orchestration worktree" }));
    expect(onOpenFolder).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: "Copy path of the orchestration worktree" })).toBeInTheDocument();
  });

  it("leaves Open folder and Copy path out once the worktree is gone", () => {
    bar({ orchestration_worktree: null });
    expect(screen.queryByRole("button", { name: /Open folder/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Copy path/ })).toBeNull();
  });

  it("flags that git remotes are allowed, and only then", () => {
    const { unmount } = render(
      <ToastProvider>
        <ApplyBar summary={summary("o1", { mode: "leader", allow_git_remotes: true })} undoing={false} onApply={vi.fn()} onUndo={vi.fn()} onOpenFolder={vi.fn()} />
      </ToastProvider>,
    );
    expect(screen.getByText("Git remotes allowed")).toBeInTheDocument();
    unmount();
    bar();
    expect(screen.queryByText("Git remotes allowed")).toBeNull();
  });

  it("shows a pending Undo while it runs", () => {
    render(
      <ToastProvider>
        <ApplyBar summary={summary("o1", { mode: "leader", apply: { ...noApply, undoable_apply_id: "a1" } })} undoing onApply={vi.fn()} onUndo={vi.fn()} onOpenFolder={vi.fn()} />
      </ToastProvider>,
    );
    expect(screen.getByRole("button", { name: "Undo last apply" })).toHaveAttribute("aria-busy", "true");
  });

  it("in a manual orchestration shows only Undo and the flag, never Apply or the worktree", () => {
    bar({ mode: "manual", allow_git_remotes: true, orchestration_worktree: "/x" }, { pending_results: 2, undoable_apply_id: "a1" });
    expect(screen.queryByRole("button", { name: "Apply to my folder" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Open folder/ })).toBeNull();
    expect(screen.queryByText(/not applied/)).toBeNull();
    expect(screen.getByRole("button", { name: "Undo last apply" })).toBeInTheDocument();
    expect(screen.getByText("Git remotes allowed")).toBeInTheDocument();
  });

  it("draws nothing in a manual orchestration with nothing to undo", () => {
    bar({ mode: "manual" });
    expect(screen.queryByRole("group", { name: "Your folder" })).toBeNull();
  });
});

describe("OrchestrationHeader with the folder line", () => {
  it("shows the line under the title when it is given the actions, and not otherwise", () => {
    const leader = summary("o1", { mode: "leader", stage: "running", orchestration_branch: "briareu/x-1", apply: { ...noApply, pending_subtasks: 1 } });
    const { unmount } = render(<OrchestrationHeader summary={leader} goalId="g" />);
    expect(screen.queryByRole("group", { name: "Your folder" })).toBeNull();
    unmount();
    render(
      <ToastProvider>
        <OrchestrationHeader summary={leader} goalId="g" apply={{ onApply: vi.fn(), onUndo: vi.fn(), undoing: false, onOpenFolder: vi.fn() }} />
      </ToastProvider>,
    );
    expect(screen.getByRole("group", { name: "Your folder" })).toHaveTextContent("1 accepted subtask not applied");
  });
});

describe("ApplyBar: the files an undo left (manual orchestration)", () => {
  const undone = (left: number): ApplyView =>
    applyView("a1", "o1", {
      state: "undone",
      undoable: false,
      undone_at: 5_000,
      undo: {
        restored: ["src/form.ts"],
        left: Array.from({ length: left }, (_, index) => ({ path: `src/left-${String(index)}.ts`, reason: "changed_after" as const })),
      },
    });

  async function manualBar(mode: "manual" | "leader", applies: ApplyView[]) {
    const transport = readyTransport().on("get_orchestration", { ...detail("o1"), applies });
    const rendered = renderWithStore(
      <ApplyBar
        summary={summary("o1", { mode, apply: { ...noApply } })}
        undoing={false}
        onApply={vi.fn()}
        onUndo={vi.fn()}
        onOpenFolder={vi.fn()}
      />,
      transport,
    );
    rendered.store.reloadOrchestration("o1");
    await waitFor(() => {
      expect(rendered.store.getState().details.get("o1")?.status).toBe("ready");
    });
    return rendered;
  }

  it("offers Show files on the last-apply line, and opens the undo result", async () => {
    const { user } = await manualBar("manual", [undone(2)]);
    const show = await screen.findByRole("button", { name: "Show files" });
    expect(screen.getByRole("group", { name: "Your folder" })).toHaveTextContent("Undid the apply of 1 subtask: 1 file restored, 2 left as they are.");
    await user.click(show);
    const dialog = await screen.findByRole("dialog", { name: "Undid the apply of 1 subtask" });
    expect(within(dialog).getByText("src/left-0.ts")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("offers nothing when the undo left no file, and nothing in a leader orchestration", async () => {
    const first = await manualBar("manual", [undone(0)]);
    expect(screen.queryByRole("button", { name: "Show files" })).toBeNull();
    first.unmount();
    await manualBar("leader", [undone(2)]);
    expect(await screen.findByText("Nothing accepted yet")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show files" })).toBeNull();
  });
});
