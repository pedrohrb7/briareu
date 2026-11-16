import { screen } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { ChangedFile } from "../../bindings/ChangedFile";
import { changeDiff, codeDiff, textDiff } from "../../test/diffFixtures";
import { mockLayout } from "../../test/layout";
import { readyTransport, renderWithStore } from "../../test/render";
import { ChangesDialog } from "./ChangesDialog";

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

const files: ChangedFile[] = [
  { path: "src/a.ts", status: "modified" },
  { path: "src/new.ts", status: "renamed", old_path: "src/old.ts" },
];

function open(options: { initialPath?: string; onClose?: () => void; source?: "worker" | "branch" } = {}) {
  const transport = readyTransport().on("get_change_diff", (request) => {
    const params = request.params;
    if (params.path === "big.sql") {
      return changeDiff(
        codeDiff("big.sql", {
          kind: "too_large",
          reason: "version_size",
          old_folder: null,
          new_folder: { kind: "worker", worker_id: "w1" },
        }),
      );
    }
    return changeDiff(textDiff(params.path), { uncommitted_unavailable: params.path === "src/a.ts" });
  });
  const onClose = options.onClose ?? vi.fn();
  const rendered = renderWithStore(
    <ChangesDialog
      open
      title="Changes of s2 CSV formatter"
      onClose={onClose}
      orchestrationId="o1"
      source={
        options.source === "branch" ? { kind: "branch", summary_id: "sm1" } : { kind: "worker", worker_id: "w1" }
      }
      files={[...files, { path: "big.sql", status: "added" }]}
      initialPath={options.initialPath}
    />,
    transport,
  );
  return { ...rendered, onClose };
}

describe("ChangesDialog (Design 16.9)", () => {
  it("is a dialog with the title, the files and a Close button, and shows no diff until one is chosen", () => {
    const { onClose, transport } = open();
    expect(screen.getByRole("dialog", { name: "Changes of s2 CSV formatter" })).toBeInTheDocument();
    expect(screen.getAllByRole("option")).toHaveLength(3);
    expect(screen.getByText("Select a file to see its changes")).toBeInTheDocument();
    expect(transport.callsTo("get_change_diff")).toHaveLength(0);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("reads the diff of the chosen file from the worker, and shows the note of rule 44", async () => {
    const { user, transport } = open();
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByRole("heading", { name: /^src\/a\.ts/ })).toBeInTheDocument();
    expect(screen.getByText(/uncommitted files are no longer available/)).toBeInTheDocument();
    expect(transport.callsTo("get_change_diff")[0]).toMatchObject({
      params: { orchestration_id: "o1", source: { kind: "worker", worker_id: "w1" }, path: "src/a.ts", whole_file: false },
    });
  });

  it("reads the branch when the source is a summary, and opens on the file it was given", async () => {
    const { transport } = open({ source: "branch", initialPath: "src/new.ts" });
    expect(await screen.findByRole("heading", { name: /^src\/new\.ts/ })).toBeInTheDocument();
    expect(transport.callsTo("get_change_diff")[0]).toMatchObject({
      params: { source: { kind: "branch", summary_id: "sm1" }, path: "src/new.ts" },
    });
    expect(screen.getByRole("option", { name: /Renamed from src\/old\.ts to src\/new\.ts/ })).toHaveAttribute(
      "aria-selected",
      "true",
    );
  });

  it("asks for the whole file", async () => {
    const { user, transport } = open({ initialPath: "src/new.ts" });
    await user.click(await screen.findByRole("button", { name: "Show whole file" }));
    expect(transport.callsTo("get_change_diff").at(-1)).toMatchObject({ params: { whole_file: true } });
  });

  it("Escape in the diff goes back to the list and keeps the dialog open; Escape in the list closes it", async () => {
    const { user, onClose } = open({ initialPath: "src/new.ts" });
    await screen.findByRole("heading", { name: /^src\/new\.ts/ });
    screen.getByRole("region", { name: /Changes in/ }).focus();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("listbox")).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes with the Close button", async () => {
    const { user, onClose } = open();
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("opens the folder of a file that is too large through the shell", async () => {
    const { user, transport } = open({ initialPath: "big.sql" });
    await user.click(await screen.findByRole("button", { name: "Open folder" }));
    expect(transport.opened).toEqual([{ kind: "worktree", orchestrationId: "o1", workerId: "w1" }]);
  });

  it("says why the folder could not be opened", async () => {
    const { user, transport } = open({ initialPath: "big.sql" });
    transport.openFolderResult = { ok: false, code: "missing", message: "gone" };
    await user.click(await screen.findByRole("button", { name: "Open folder" }));
    expect(await screen.findByText("That folder no longer exists.")).toBeInTheDocument();
  });
});
