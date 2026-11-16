import { screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { applyFileDiff, textDiff } from "../../test/diffFixtures";
import { applyPreview, applyView } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";
import { ApplyActionsProvider } from "./ApplyActionsProvider";
import { useApplyActions } from "./applyActionsContext";

function Buttons() {
  const actions = useApplyActions();
  return (
    <>
      <button
        type="button"
        onClick={() => {
          actions.openApply();
        }}
      >
        open
      </button>
      <button
        type="button"
        onClick={() => {
          actions.undo("a1");
        }}
      >
        undo
      </button>
    </>
  );
}

function setup() {
  const transport = readyTransport().on("preview_apply", applyPreview()).on("get_apply_diff", applyFileDiff("src/form.ts", textDiff("src/form.ts")));
  return renderWithStore(
    <ApplyActionsProvider orchestrationId="o1">
      <Buttons />
    </ApplyActionsProvider>,
    transport,
  );
}

describe("ApplyActionsProvider", () => {
  it("opens the apply dialog, and after an apply says what happened with an Undo that undoes it", async () => {
    const { user, transport } = setup();
    const applied = applyView("a1", "o1", {
      folder: "/home/user/sales",
      subtasks: [
        { task_id: "t1", ref: "s1", title: "A", accept_commit: null },
        { task_id: "t2", ref: "s2", title: "B", accept_commit: null },
      ],
      files: [
        { path: "a", old_path: null, change: "added", outcome: "written", agent_version: null },
        { path: "b", old_path: null, change: "modified", outcome: "conflict_markers", agent_version: null },
        { path: "c", old_path: null, change: "deleted", outcome: "kept_yours", agent_version: null },
      ],
    });
    transport.on("apply", { outcome: "applied", apply: applied });
    transport.on("undo_apply", { ...applied, state: "undone", undo: { restored: ["a", "b"], left: [] }, undone_at: 3_000, undoable: false });
    await user.click(screen.getByRole("button", { name: "open" }));
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    const toast = await screen.findByText("Applied 2 subtasks to sales (main): 2 files changed, 1 with conflict markers.");
    expect(toast).toBeInTheDocument();
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByText("Undid the apply of 2 subtasks: 2 files restored.")).toBeInTheDocument();
    expect(transport.callsTo("undo_apply")[0]).toMatchObject({ params: { orchestration_id: "o1", apply_id: "a1" } });
  });

  it("offers Show files when an undo left files, and shows each with its reason", async () => {
    const { user, transport } = setup();
    transport.on("undo_apply", applyView("a1", "o1", {
      state: "undone",
      undone_at: 3_000,
      undoable: false,
      subtasks: [{ task_id: "t1", ref: "s1", title: "A", accept_commit: null }],
      undo: {
        restored: ["x"],
        left: [
          { path: "tests/a.test.ts", reason: "changed_after" },
          { path: "README.md", reason: "committed" },
          { path: "src/b.ts", reason: "staged" },
        ],
      },
    }));
    await user.click(screen.getByRole("button", { name: "undo" }));
    expect(await screen.findByText("Undid the apply of 1 subtask: 1 file restored, 3 left as they are.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show files" }));
    const dialog = await screen.findByRole("dialog", { name: "Undid the apply of 1 subtask" });
    expect(dialog).toHaveTextContent("1 file restored to how it was before");
    expect(dialog).toHaveTextContent("Left as they are 3");
    expect(dialog).toHaveTextContent("tests/a.test.ts");
    expect(dialog).toHaveTextContent("You changed it after the apply.");
    expect(dialog).toHaveTextContent("You committed it: it matches your last commit, not the apply.");
    expect(dialog).toHaveTextContent("You staged it after the apply.");
    expect(dialog).toHaveTextContent("Fix these by hand. Nothing you did after the apply was touched.");
    await user.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("says why an undo was refused", async () => {
    const { user, transport } = setup();
    transport.fail("undo_apply", { code: "apply_blocked", details: { kind: "apply_blocked", blocker: { kind: "not_last_apply" } } });
    await user.click(screen.getByRole("button", { name: "undo" }));
    expect(await screen.findByText("The apply could not be undone.")).toBeInTheDocument();
    expect(screen.getByText("Only the latest apply can be undone.")).toBeInTheDocument();
  });

  it("offers no Undo on the toast of an apply that cannot be undone", async () => {
    const { user, transport } = setup();
    transport.on("apply", { outcome: "applied", apply: applyView("a1", "o1", { undoable: false }) });
    await user.click(screen.getByRole("button", { name: "open" }));
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    await screen.findByText(/^Applied 1 subtask to repo \(main\)/);
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("throws outside the provider", () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    expect(() => renderWithStore(<Buttons />)).toThrow("useApplyActions must be used inside");
    error.mockRestore();
  });
});
