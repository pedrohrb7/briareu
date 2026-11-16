import { screen, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { ChangeDiff } from "../../bindings/ChangeDiff";
import type { WorkerView } from "../../bindings/WorkerView";
import type { RequestOf } from "../../lib/transport";
import { changeDiff, codeDiff, textDiff } from "../../test/diffFixtures";
import { worker } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { readyTransport, renderWithStore } from "../../test/render";
import { ChangedFiles } from "./ChangedFiles";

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

type Answer = (request: RequestOf<"get_change_diff">) => ChangeDiff;

function show(overrides: Partial<WorkerView>, answer?: Answer) {
  const transport = readyTransport().on(
    "get_change_diff",
    answer ?? ((request) => changeDiff(textDiff(request.params.path))),
  );
  const rendered = renderWithStore(<ChangedFiles worker={worker("w1", "o1", overrides)} />, transport);
  return { ...rendered, transport };
}

describe("ChangedFiles (rules 16 and 30)", () => {
  it("says the list is available when the worker ends, while it is queued, starting or running", () => {
    for (const state of ["queued", "starting", "running"] as const) {
      const { unmount } = show({ state, changed_files: null });
      expect(screen.getByText("Available when the worker ends.")).toBeInTheDocument();
      unmount();
    }
  });

  it("lists the files with a status letter, its word for assistive technology, and the full path in a tooltip", () => {
    show({
      state: "succeeded",
      changed_files: [
        { path: "src/new.ts", status: "added" },
        { path: "README.md", status: "modified" },
        { path: "old/gone.ts", status: "deleted" },
        { path: "bin/tool", status: "type_changed" },
      ],
    });
    const rows = within(screen.getByRole("listbox", { name: "Changed files" })).getAllByRole("option");
    expect(rows.map((row) => row.textContent)).toEqual([
      "AAdded src/new.ts",
      "MModified README.md",
      "DDeleted old/gone.ts",
      "TType changed bin/tool",
    ]);
    expect(screen.getByTitle("src/new.ts")).toBeInTheDocument();
    expect(screen.getByText("Compared with the base commit, including uncommitted changes.")).toBeInTheDocument();
  });

  it("shows a renamed file with the letter R, both paths, and the words for screen readers (Design 16.11)", () => {
    show({ state: "succeeded", changed_files: [{ path: "src/config/keys.ts", status: "renamed", old_path: "src/config/names.ts" }] });
    const row = screen.getByRole("option", { name: /Renamed from src\/config\/names\.ts to src\/config\/keys\.ts/ });
    expect(row).toHaveTextContent("R");
    expect(within(row).getByTitle("src/config/names.ts")).toBeInTheDocument();
    expect(within(row).getByTitle("src/config/keys.ts")).toBeInTheDocument();
  });

  it("says when the worker changed nothing", () => {
    show({ state: "succeeded", changed_files: [] });
    expect(screen.getByText("This worker changed no files.")).toBeInTheDocument();
  });

  it("says so when a worker that ended has no list (git could not give one)", () => {
    show({ state: "failed", changed_files: null });
    expect(screen.getByText("The list of changed files was not recorded for this worker.")).toBeInTheDocument();
  });

  it("keeps the file name visible when a folder is long: the name and the folder are separate spans", () => {
    show({ state: "succeeded", changed_files: [{ path: `${"deep/".repeat(30)}file.ts`, status: "added" }] });
    const path = screen.getByTitle(/file\.ts$/);
    expect(path.children).toHaveLength(2);
    expect(path.children[1]).toHaveTextContent("file.ts");
  });
});

describe("ChangedFiles diff (rules 28 to 30, 43 to 45)", () => {
  const changed: Partial<WorkerView> = {
    state: "succeeded",
    changed_files: [
      { path: "src/a.ts", status: "modified" },
      { path: "src/b.ts", status: "added" },
    ],
  };

  it("loads nothing until a file is selected, then shows its diff for this worker with Back to files and the basis line kept", async () => {
    const { user, transport } = show(changed);
    expect(transport.callsTo("get_change_diff")).toHaveLength(0);

    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByRole("heading", { name: /^src\/a\.ts/ })).toBeInTheDocument();
    expect(transport.callsTo("get_change_diff")[0]).toMatchObject({
      params: { orchestration_id: "o1", source: { kind: "worker", worker_id: "w1" }, path: "src/a.ts", whole_file: false },
    });
    expect(screen.getByText("Compared with the base commit, including uncommitted changes.")).toBeInTheDocument();
    expect(screen.queryByRole("listbox")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Back to files" }));
    expect(screen.getByRole("listbox", { name: "Changed files" })).toHaveFocus();
  });

  it("asks for the whole file on Show whole file", async () => {
    const { user, transport } = show(changed);
    await user.click(screen.getByRole("option", { name: /src\/b\.ts/ }));
    await user.click(await screen.findByRole("button", { name: "Show whole file" }));
    expect(transport.callsTo("get_change_diff").at(-1)).toMatchObject({ params: { path: "src/b.ts", whole_file: true } });
  });

  it("says the uncommitted files are no longer available when the core says so (rule 44)", async () => {
    const { user } = show(changed, (request) => changeDiff(textDiff(request.params.path), { uncommitted_unavailable: true }));
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByText(/uncommitted files are no longer available/)).toBeInTheDocument();
  });

  it("does not show that note when the files are there", async () => {
    const { user } = show(changed);
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    await screen.findByRole("heading", { name: /^src\/a\.ts/ });
    expect(screen.queryByText(/no longer available/)).toBeNull();
  });

  it("gives the reason when the changes are unavailable (rule 45) and keeps the list", async () => {
    const { user } = show(changed, (request) =>
      changeDiff(codeDiff(request.params.path, { kind: "unavailable", reason: "no_recorded_commit", message: "No commit was recorded for this worker." })),
    );
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByText("Changes unavailable")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Back to files" }));
    expect(within(screen.getByRole("listbox")).getAllByRole("option")).toHaveLength(2);
  });

  it("shows the error with Try again when the diff cannot be read", async () => {
    const transport = readyTransport().fail("get_change_diff", { code: "internal", message: "git went away" });
    const { user } = renderWithStore(<ChangedFiles worker={worker("w1", "o1", changed)} />, transport);
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByRole("button", { name: "Try again" })).toBeInTheDocument();
    expect(screen.getByText("git went away")).toBeInTheDocument();
  });

  it("opens the worker's folder from a file that is too large", async () => {
    const { user, transport } = show(changed, (request) =>
      changeDiff(
        codeDiff(request.params.path, {
          kind: "too_large",
          reason: "version_size",
          old_folder: null,
          new_folder: { kind: "worker", worker_id: "w1" },
        }),
      ),
    );
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    await user.click(await screen.findByRole("button", { name: "Open folder" }));
    expect(transport.opened).toEqual([{ kind: "worktree", orchestrationId: "o1", workerId: "w1" }]);
  });
});
