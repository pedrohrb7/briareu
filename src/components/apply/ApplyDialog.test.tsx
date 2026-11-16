import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { ApplyConflict } from "../../bindings/ApplyConflict";
import type { ApplyFileDiff } from "../../bindings/ApplyFileDiff";
import type { ApplyOutcome } from "../../bindings/ApplyOutcome";
import type { ApplyPreview } from "../../bindings/ApplyPreview";
import { applyFileDiff, conflictFileDiff, textDiff } from "../../test/diffFixtures";
import { applyConflict, applyPreview, applyView } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { readyTransport, renderWithStore } from "../../test/render";
import { ApplyDialog } from "./ApplyDialog";

let restoreLayout: () => void;
beforeAll(() => {
  Element.prototype.scrollIntoView = vi.fn();
});
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 160, row: 16 });
});
afterEach(() => {
  restoreLayout();
});

const files = [
  { path: "src/new.ts", old_path: null, change: "added", combined: false },
  { path: "src/old.ts", old_path: null, change: "modified", combined: true },
] as const;
const preview = (overrides: Partial<ApplyPreview> = {}): ApplyPreview =>
  applyPreview({
    files: [...files],
    unchanged: ["src/same.ts"],
    subtasks: [
      { task_id: "t1", ref: "s1", title: "CSV formatter", accept_commit: "aaaaaaa" },
      { task_id: "t2", ref: "s2", title: "Export button", accept_commit: "bbbbbbb" },
    ],
    ...overrides,
  });

const deleted: ApplyConflict = applyConflict("README.md", {
  kind: "deleted_by_you",
  yours: { action: "deleted", to: null },
  resolution: "keep_yours",
  agent_version: "e71b5f0:README.md",
});
const text: ApplyConflict = applyConflict("src/client.tsx");
const conflicting = preview({ conflicts: [text, deleted] });

function keepsYoursDiff(path: string): ApplyFileDiff {
  const base = conflictFileDiff(path);
  return base.view.kind === "conflict"
    ? { ...base, view: { ...base.view, conflict: deleted, markers: { kind: "keeps_yours", agent_version: "e71b5f0:README.md" } } }
    : base;
}

interface Options {
  preview?: ApplyPreview;
  workerId?: string | null;
  outcome?: ApplyOutcome;
}

function open({ preview: first = preview(), workerId = null, outcome }: Options = {}) {
  const onClose = vi.fn();
  const onApplied = vi.fn();
  const transport = readyTransport()
    .on("preview_apply", first)
    .on("get_apply_diff", (request): ApplyFileDiff => {
      const path = request.params.path;
      if (path === "README.md") {
        return keepsYoursDiff(path);
      }
      if (conflicting.conflicts.some((conflict) => conflict.path === path)) {
        return conflictFileDiff(path);
      }
      if (path === "src/same.ts") {
        return { path, as_of: 5_000, view: { kind: "already_in_folder" } };
      }
      return applyFileDiff(path, textDiff(path), { view: { kind: "write", diff: textDiff(path), combined: path === "src/old.ts" } });
    })
    .on("apply", outcome ?? { outcome: "applied", apply: applyView("a1", "o1") });
  const rendered = renderWithStore(
    <ApplyDialog open orchestrationId="o1" workerId={workerId} onClose={onClose} onApplied={onApplied} />,
    transport,
  );
  return { ...rendered, onClose, onApplied };
}

describe("ApplyDialog: the preview", () => {
  it("loads the preview, then names the folder, its branch, the subtasks and the files by kind", async () => {
    const { transport } = open();
    expect(screen.getByRole("status")).toHaveTextContent("Checking what the apply will do");
    expect(await screen.findByText("/repo")).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Apply to my folder" })).toBeInTheDocument();
    expect(screen.getByText("on main")).toBeInTheDocument();
    expect(screen.getByText(/Brings 2 subtasks: s1 CSV formatter and s2 Export button\./)).toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: "Files in this apply" });
    expect(within(list).getAllByRole("option")).toHaveLength(3);
    expect(list).toHaveTextContent("Added");
    expect(list).toHaveTextContent("Changed");
    expect(list).toHaveTextContent("Already in your folder");
    expect(screen.getByText("Combined with your edits")).toBeInTheDocument();
    expect(screen.getByText("Select a file to see its changes")).toBeInTheDocument();
    expect(screen.getByText(/Nothing is staged, committed or pushed/)).toBeInTheDocument();
    expect(transport.callsTo("preview_apply")[0]).toMatchObject({ params: { orchestration_id: "o1" } });
    expect(transport.callsTo("get_apply_diff")).toHaveLength(0);
  });

  it("says when the folder is on another branch than the start", async () => {
    open({ preview: preview({ branch_differs: true, start_branch: "main", folder_branch: "feature/x" }) });
    expect(await screen.findByText("on feature/x")).toBeInTheDocument();
    expect(screen.getByText(/The orchestration started from main\. Applying works on whatever branch is checked out\./)).toBeInTheDocument();
  });

  it("shows the as-of time and Refresh above the list, and asks for a new preview on Refresh", async () => {
    const { user, transport } = open();
    await screen.findByRole("listbox", { name: "Files in this apply" });
    expect(screen.getByText(/^As of \d\d:\d\d$/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() => {
      expect(transport.callsTo("preview_apply")).toHaveLength(2);
    });
  });

  it("shows the diff of the selected file with the token of the preview", async () => {
    const { user, transport } = open();
    await user.click(await screen.findByRole("option", { name: /src\/new\.ts/ }));
    expect(await screen.findByRole("heading", { name: /^src\/new\.ts/ })).toBeInTheDocument();
    expect(transport.callsTo("get_apply_diff")[0]).toMatchObject({
      params: { orchestration_id: "o1", token: "token-1", path: "src/new.ts", whole_file: null },
    });
  });

  it("labels a combined file and a file that is already in the folder", async () => {
    const { user } = open();
    await user.click(await screen.findByRole("option", { name: /src\/old\.ts/ }));
    expect(await screen.findByText("Only the agents' lines show as changes; your own edits are context.")).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: /src\/same\.ts/ }));
    expect(await screen.findByText("Your folder has this file as the agents left it, so the apply does not touch it.")).toBeInTheDocument();
  });

  it("keeps Apply and Cancel enabled while a diff fails, and offers Refresh when the preview expired", async () => {
    const { user, transport } = open();
    transport.fail("get_apply_diff", { code: "preview_expired" });
    await user.click(await screen.findByRole("option", { name: /src\/new\.ts/ }));
    expect(await screen.findByText(/This preview is out of date/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(screen.getAllByRole("button", { name: "Refresh" }).length).toBeGreaterThan(0);
  });

  it("applies with the token of the preview and no confirmation, and reports the apply", async () => {
    const { user, transport, onApplied } = open();
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    await waitFor(() => {
      expect(onApplied).toHaveBeenCalledWith(expect.objectContaining({ id: "a1" }));
    });
    expect(transport.callsTo("apply")[0]).toMatchObject({ params: { orchestration_id: "o1", token: "token-1", conflict_markers: null } });
  });

  it("shows the applying state while the apply runs, with Cancel disabled and Escape ignored", async () => {
    let release: (() => void) | undefined;
    const { user, transport } = open();
    transport.on(
      "apply",
      () =>
        new Promise<ApplyOutcome>((resolve) => {
          release = () => {
            resolve({ outcome: "applied", apply: applyView("a1", "o1") });
          };
        }),
    );
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    expect(await screen.findByRole("dialog", { name: "Applying to my folder" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(screen.getByText("Writing 2 files")).toBeInTheDocument();
    expect(screen.getByText(/It cannot be stopped halfway/)).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Applying to my folder" })).toBeInTheDocument();
    release?.();
  });

  it("shows the new preview and says the folder changed when the outcome is changed", async () => {
    const next = preview({ folder_branch: "feature/x", token: "token-2", as_of: 9_000 });
    const { user } = open({ outcome: { outcome: "changed", preview: next } });
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    expect(await screen.findByText(/Your folder changed since this preview: it is now on feature\/x\. Nothing was written\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply" })).toBeEnabled();
  });

  it("names Apply this result for a manual orchestration and asks for that worker's preview", async () => {
    const { transport } = open({
      workerId: "w1",
      preview: preview({ source: "worker", subtasks: [{ task_id: "t1", ref: null, title: "YAML fixtures", accept_commit: null }] }),
    });
    expect(await screen.findByRole("dialog", { name: "Apply this result" })).toBeInTheDocument();
    expect(await screen.findByText(/Brings the result of YAML fixtures: 2 changed files, as uncommitted changes/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply this result" })).toBeInTheDocument();
    expect(transport.callsTo("preview_apply")[0]).toMatchObject({ params: { orchestration_id: "o1", worker_id: "w1" } });
  });

  it("Cancel and Escape close it", async () => {
    const { user, onClose } = open();
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe("ApplyDialog: errors", () => {
  it("says why the apply cannot start, from the blocker, and offers Try again", async () => {
    const { user, transport } = open();
    await screen.findByRole("button", { name: "Refresh" });
    transport.fail("preview_apply", {
      code: "apply_blocked",
      details: { kind: "apply_blocked", blocker: { kind: "operation_in_progress", operation: "rebase" } },
    });
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText(/A rebase is in progress in your folder\. Finish or abort it there, then try again\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close" })).toBeInTheDocument();
  });

  it("says the folder was put back when the apply failed and was rolled back", async () => {
    const { user, transport } = open();
    transport.fail("apply", {
      code: "apply_failed",
      message: "write failed",
      details: {
        kind: "apply_failed",
        apply: applyView("a1", "o1", { state: "rolled_back", rollback: { reason: "io_error", message: "disk full", left: [] } }),
      },
    });
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    expect(await screen.findByText(/disk full Your folder was put back as it was\./)).toBeInTheDocument();
  });

  it("offers Refresh when the apply finds the preview expired", async () => {
    const { user, transport } = open();
    transport.fail("apply", { code: "preview_expired" });
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    expect(await screen.findByText(/This preview is out of date\. Refresh to check/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
  });
});

describe("ApplyDialog: conflicts (rule 9)", () => {
  it("lists the conflicting files with what both sides did and offers only Cancel and Review conflict markers", async () => {
    const { transport } = open({ preview: conflicting });
    expect(await screen.findByRole("dialog", { name: "2 files conflict with your changes" })).toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: "Conflicting files" });
    expect(list).toHaveTextContent("You and the agents changed the same lines.");
    expect(list).toHaveTextContent("You deleted it, and the agents changed it.");
    expect(screen.getByText("2 more files apply without conflict.")).toBeInTheDocument();
    expect(screen.getByText(/can break your running project until you resolve them/)).toBeInTheDocument();
    const buttons = within(screen.getByRole("dialog")).getAllByRole("button").map((button) => button.textContent);
    expect(buttons).toContain("Cancel");
    expect(buttons).toContain("Review conflict markers");
    expect(buttons).not.toContain("Apply");
    expect(buttons).not.toContain("Apply with conflict markers");
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    });
    expect(transport.callsTo("apply")).toHaveLength(0);
  });

  it("shows the three views of the selected file as tabs, markers first", async () => {
    const { user, transport } = open({ preview: conflicting });
    expect(await screen.findByRole("tab", { name: "With conflict markers", selected: true })).toBeInTheDocument();
    expect(await screen.findByText(/your folder now against the file as it would be written/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Your change" }));
    expect(await screen.findByText(/Your change: the start of the orchestration against your folder now\./)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "The agents' change" }));
    expect(screen.getByRole("tab", { name: "The agents' change", selected: true })).toBeInTheDocument();
    expect(transport.callsTo("get_apply_diff").length).toBeGreaterThan(0);
  });

  it("Enter on a file moves focus to its diff; Escape returns to the list; a second Escape closes", async () => {
    const { user, onClose } = open({ preview: conflicting });
    await screen.findByRole("tab", { name: "With conflict markers", selected: true });
    const list = screen.getByRole("listbox", { name: "Conflicting files" });
    list.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(document.activeElement).toHaveAttribute("data-diff-focus");
    });
    await user.keyboard("{Escape}");
    expect(list).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalled();
  });

  it("a click on a file moves focus to its diff, also for a file that keeps yours", async () => {
    const { user } = open({ preview: conflicting });
    await user.click(await screen.findByRole("option", { name: /README\.md/ }));
    await waitFor(() => {
      expect(document.activeElement).toHaveAttribute("data-diff-focus");
    });
    expect(document.activeElement).toHaveTextContent("Your version stays");
  });

  it("shows the sentence of a file that keeps your version, in the third tab", async () => {
    const { user } = open({ preview: conflicting });
    await user.click(await screen.findByRole("option", { name: /README\.md/ }));
    expect(await screen.findByText("Your version stays; the agents' version is named in the result")).toBeInTheDocument();
    expect(screen.getByText(/The agents' version can be read at e71b5f0:README\.md\./)).toBeInTheDocument();
    expect(screen.getByText("This file keeps your version. Cancel leaves everything as it is.")).toBeInTheDocument();
  });

  it("goes to the conflicts state when an apply without confirmation meets conflicts", async () => {
    const { user } = open({ outcome: { outcome: "conflicts", preview: conflicting } });
    await user.click(await screen.findByRole("button", { name: "Apply" }));
    expect(await screen.findByRole("dialog", { name: "2 files conflict with your changes" })).toBeInTheDocument();
  });
});

describe("ApplyDialog: the confirmation of conflict markers (rules 52 to 56)", () => {
  async function toConfirmation(options: Options = {}) {
    const opened = open({ preview: conflicting, ...options });
    await opened.user.click(await screen.findByRole("button", { name: "Review conflict markers" }));
    await screen.findByRole("dialog", { name: "Apply with conflict markers?" });
    return opened;
  }

  it("names the groups, opens the first file that gets markers and puts focus on Back", async () => {
    await toConfirmation();
    const list = screen.getByRole("listbox", { name: "Conflicting files" });
    expect(list).toHaveTextContent("Get conflict markers");
    expect(list).toHaveTextContent("Keep your version");
    expect(list).toHaveTextContent("Agents' version: e71b5f0:README.md");
    expect(await screen.findByText(/With conflict markers: src\/client\.tsx, the first file that gets markers/)).toBeInTheDocument();
    expect(
      screen.getByText("Conflict markers can break your running project until you resolve them. Undo last apply puts every file back."),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Back" })).toHaveFocus();
    });
    expect(screen.getByRole("button", { name: "Write conflict markers to 1 file" })).toHaveAttribute("data-variant", "danger");
    expect(screen.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
  });

  it("Enter on Back goes back and writes nothing; Escape goes back too", async () => {
    const { user, transport } = await toConfirmation();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Back" })).toHaveFocus();
    });
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("dialog", { name: "2 files conflict with your changes" })).toBeInTheDocument();
    expect(transport.callsTo("apply")).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Review conflict markers" }));
    await screen.findByRole("dialog", { name: "Apply with conflict markers?" });
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("dialog", { name: "2 files conflict with your changes" })).toBeInTheDocument();
    expect(transport.callsTo("apply")).toHaveLength(0);
  });

  it("never confirms with Enter alone: only the named button sends the preview's counts", async () => {
    const { user, transport, onApplied } = await toConfirmation();
    await user.keyboard("{Enter}");
    expect(transport.callsTo("apply")).toHaveLength(0);
    await user.click(await screen.findByRole("button", { name: "Review conflict markers" }));
    await user.click(await screen.findByRole("button", { name: "Write conflict markers to 1 file" }));
    await waitFor(() => {
      expect(onApplied).toHaveBeenCalled();
    });
    expect(transport.callsTo("apply")).toHaveLength(1);
    expect(transport.callsTo("apply")[0]).toMatchObject({
      params: { token: "token-1", conflict_markers: { with_markers: 1, keep_yours: 1 } },
    });
  });

  it("Cancel writes nothing", async () => {
    const { user, transport, onClose } = await toConfirmation();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalled();
    expect(transport.callsTo("apply")).toHaveLength(0);
  });

  it("lets another file be read, and shows a file that keeps yours with its sentence", async () => {
    const { user } = await toConfirmation();
    await user.click(screen.getByRole("option", { name: /README\.md/ }));
    expect(await screen.findByText("Your version stays; the agents' version is named in the result")).toBeInTheDocument();
  });

  it("Enter on a file moves focus to its diff; Escape returns to the list; a second Escape goes back", async () => {
    const { user, transport } = await toConfirmation();
    await screen.findByText(/With conflict markers: src\/client\.tsx/);
    const list = screen.getByRole("listbox", { name: "Conflicting files" });
    list.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(document.activeElement).toHaveAttribute("data-diff-focus");
    });
    await user.keyboard("{Escape}");
    expect(list).toHaveFocus();
    expect(screen.getByRole("dialog", { name: "Apply with conflict markers?" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("dialog", { name: "2 files conflict with your changes" })).toBeInTheDocument();
    expect(transport.callsTo("apply")).toHaveLength(0);
  });

  it("names the button for the files that keep yours when no file gets markers", async () => {
    const { user } = open({ preview: preview({ conflicts: [deleted] }) });
    await user.click(await screen.findByRole("button", { name: "Review conflict markers" }));
    expect(await screen.findByText("Nothing is written yet. Only files that keep your version conflict.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Apply and keep your version of 1 file" })).toBeInTheDocument();
    expect(screen.getByText(/No file gets conflict markers: your version of these files stays\./)).toBeInTheDocument();
  });

  it("voids the confirmation when the folder changed while confirming: the new conflicts need the step again", async () => {
    const next = preview({ conflicts: [text], token: "token-2", as_of: 9_000 });
    const { user, transport } = await toConfirmation({ outcome: { outcome: "changed", preview: next } });
    await user.click(screen.getByRole("button", { name: "Write conflict markers to 1 file" }));
    expect(await screen.findByRole("dialog", { name: "1 file conflicts with your changes" })).toBeInTheDocument();
    expect(screen.getByText(/Your folder changed while you were reviewing the conflict markers\. Nothing was written/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Write conflict markers/ })).toBeNull();
    expect(transport.callsTo("apply")).toHaveLength(1);
    transport.on("apply", { outcome: "applied", apply: applyView("a1", "o1") });
    await user.click(screen.getByRole("button", { name: "Review conflict markers" }));
    await user.click(await screen.findByRole("button", { name: "Write conflict markers to 1 file" }));
    await waitFor(() => {
      expect(transport.callsTo("apply")).toHaveLength(2);
    });
    expect(transport.callsTo("apply")[1]).toMatchObject({ params: { token: "token-2" } });
  });
});
