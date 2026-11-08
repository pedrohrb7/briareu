import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { WorkerView } from "../../bindings/WorkerView";
import { worker } from "../../test/fixtures";
import { ChangedFiles } from "./ChangedFiles";

const show = (overrides: Partial<WorkerView>) => render(<ChangedFiles worker={worker("w1", "o1", overrides)} />);

describe("ChangedFiles (rule 16)", () => {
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
    const rows = within(screen.getByRole("list", { name: "Changed files" })).getAllByRole("listitem");
    expect(rows.map((row) => row.textContent)).toEqual([
      "AAddedsrc/new.ts",
      "MModifiedREADME.md",
      "DDeletedold/gone.ts",
      "TType changedbin/tool",
    ]);
    expect(screen.getByTitle("src/new.ts")).toBeInTheDocument();
    expect(screen.getByText("Compared with the base commit, including uncommitted changes.")).toBeInTheDocument();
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
