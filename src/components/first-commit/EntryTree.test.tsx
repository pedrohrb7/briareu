import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import type { FirstCommitEntries } from "../../bindings/FirstCommitEntries";
import { apiError, fileEntry, flaggedPreview, folderEntry, FLAGGED, SRC_ENTRIES, TOP } from "../../test/firstCommitFixtures";
import { EntryTree } from "./EntryTree";

function setup(overrides: Partial<Parameters<typeof EntryTree>[0]> = {}) {
  const loadFolder = vi.fn((dir: string): Promise<FirstCommitEntries> => Promise.resolve(dir === "src" ? SRC_ENTRIES : { dir, entries: [] }));
  const user = userEvent.setup();
  render(<EntryTree top={TOP} flagged={[]} loadFolder={loadFolder} header={<span>As of 14:03</span>} {...overrides} />);
  return { loadFolder, user, tree: screen.getByRole("tree", { name: "Files that go into the first commit" }) };
}

const active = (tree: HTMLElement): string => document.getElementById(tree.getAttribute("aria-activedescendant") ?? "")?.getAttribute("aria-label") ?? "";

describe("EntryTree reading", () => {
  it("lists the top level, folders first, each row read with its kind, counts and state", () => {
    setup();
    const names = screen.getAllByRole("treeitem").map((row) => row.getAttribute("aria-label"));
    expect(names).toEqual([
      "assets, folder, 9 files, 388 KB, collapsed",
      "src, folder, 96 files, 3.1 MB, collapsed",
      "templates, folder, 14 files, 612 KB, collapsed",
      ".editorconfig, file, 214 B",
      ".prettierrc, file, 96 B",
      "LICENSE, file, 1.1 KB",
    ]);
  });

  it("gives levels, positions and the expanded state to assistive technology", () => {
    setup();
    const src = screen.getByRole("treeitem", { name: /^src,/ });
    expect(src).toHaveAttribute("aria-level", "1");
    expect(src).toHaveAttribute("aria-posinset", "2");
    expect(src).toHaveAttribute("aria-setsize", "6");
    expect(src).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("treeitem", { name: /^LICENSE/ })).not.toHaveAttribute("aria-expanded");
  });

  it("reads the reason of a flagged row", () => {
    const preview = flaggedPreview();
    setup({ top: preview.top, flagged: preview.flagged });
    expect(screen.getByRole("treeitem", { name: ".env, file, 1.1 KB, may hold a secret" })).toBeInTheDocument();
    expect(
      screen.getByRole("treeitem", { name: "node_modules, folder, 2,411 files, 1.2 GB, collapsed, usually build or dependency output" }),
    ).toBeInTheDocument();
    // A folder that only holds a flagged file is not flagged itself.
    expect(screen.getByRole("treeitem", { name: "backup, folder, 1 file, 72 MiB, collapsed" })).toBeInTheDocument();
  });

  it("names a large file in MiB", () => {
    const top = [fileEntry("dump.sql", 75_497_472)];
    setup({ top, flagged: [{ kind: "large_file", path: "dump.sql", files: 1, bytes: 75_497_472 }] });
    expect(screen.getByRole("treeitem", { name: "dump.sql, file, 72 MiB, over 50 MiB" })).toBeInTheDocument();
  });

  it("shows control and bidirectional characters of a name as visible symbols", () => {
    setup({ top: [fileEntry("bad‮name\u0007.txt", 10)] });
    const row = screen.getByRole("treeitem");
    expect(row.getAttribute("aria-label")).toBe("bad<U+202E>name␇.txt, file, 10 B");
    expect(row).not.toHaveTextContent("‮");
  });
});

describe("EntryTree keyboard", () => {
  it("is one tab stop whose cursor starts on the first row", async () => {
    const { user, tree } = setup();
    expect(tree).toHaveAttribute("tabindex", "0");
    expect(screen.getAllByRole("treeitem").every((row) => !row.hasAttribute("tabindex"))).toBe(true);
    await user.tab();
    expect(tree).toHaveFocus();
    expect(active(tree)).toBe("assets, folder, 9 files, 388 KB, collapsed");
    await user.tab();
    expect(tree).not.toHaveFocus();
  });

  it("moves with Down, Up, End and Home", async () => {
    const { user, tree } = setup();
    await user.tab();
    await user.keyboard("{ArrowDown}");
    expect(active(tree)).toMatch(/^src,/);
    await user.keyboard("{ArrowUp}");
    expect(active(tree)).toMatch(/^assets,/);
    await user.keyboard("{End}");
    expect(active(tree)).toMatch(/^LICENSE,/);
    await user.keyboard("{ArrowDown}");
    expect(active(tree)).toMatch(/^LICENSE,/);
    await user.keyboard("{Home}");
    expect(active(tree)).toMatch(/^assets,/);
  });

  it("expands a folder with Right, loading its children once", async () => {
    const { user, tree, loadFolder } = setup();
    await user.tab();
    await user.keyboard("{ArrowDown}{ArrowRight}");
    expect(loadFolder).toHaveBeenCalledExactlyOnceWith("src");
    expect(await screen.findByRole("treeitem", { name: "index.ts, file, 1.4 KB" })).toHaveAttribute("aria-level", "2");
    expect(active(tree)).toBe("src, folder, 96 files, 3.1 MB, expanded");
    // Collapse and expand again: nothing is asked twice.
    await user.keyboard("{ArrowLeft}{ArrowRight}");
    expect(loadFolder).toHaveBeenCalledTimes(1);
  });

  it("shows a Loading row while a folder is being read", async () => {
    let release: (value: FirstCommitEntries) => void = () => undefined;
    const loadFolder = vi.fn(() => new Promise<FirstCommitEntries>((resolve) => (release = resolve)));
    const { user } = setup({ loadFolder });
    await user.tab();
    await user.keyboard("{ArrowDown}{Enter}");
    expect(screen.getByText("Loading")).toBeInTheDocument();
    release(SRC_ENTRIES);
    await waitFor(() => {
      expect(screen.queryByText("Loading")).not.toBeInTheDocument();
    });
    expect(screen.getByRole("treeitem", { name: /^components,/ })).toBeInTheDocument();
  });

  it("goes to the first child with Right on an open folder, and to the parent with Left", async () => {
    const { user, tree } = setup();
    await user.tab();
    await user.keyboard("{ArrowDown}{ArrowRight}");
    await screen.findByRole("treeitem", { name: /^components,/ });
    await user.keyboard("{ArrowRight}");
    expect(active(tree)).toMatch(/^components,/);
    await user.keyboard("{ArrowLeft}");
    expect(active(tree)).toMatch(/^src,.*expanded/);
    await user.keyboard("{ArrowLeft}");
    expect(active(tree)).toMatch(/^src,.*collapsed/);
    expect(screen.queryByRole("treeitem", { name: /^components,/ })).not.toBeInTheDocument();
  });

  it("toggles a folder with Enter, does nothing on a file, and never leaves the tree", async () => {
    const { user, tree } = setup();
    await user.tab();
    await user.keyboard("{End}{Enter}");
    expect(screen.getAllByRole("treeitem")).toHaveLength(6);
    await user.keyboard("{Home}{Enter}");
    expect(screen.getByRole("treeitem", { name: /^assets,.*expanded/ })).toBeInTheDocument();
    expect(tree).toHaveFocus();
  });

  it("expands and collapses with a click", async () => {
    const { user } = setup();
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(await screen.findByRole("treeitem", { name: /^lib,/ })).toBeInTheDocument();
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(screen.queryByRole("treeitem", { name: /^lib,/ })).not.toBeInTheDocument();
  });
});

describe("EntryTree when a folder cannot be read", () => {
  it("says the preview is out of date for preview_expired", async () => {
    const loadFolder = vi.fn(() => Promise.reject(apiError("preview_expired")));
    const { user } = setup({ loadFolder });
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(await screen.findByText("This preview is out of date. Use Refresh.")).toBeInTheDocument();
  });

  it("says so for any other failure, and asks again when the folder is opened again", async () => {
    const loadFolder = vi
      .fn<(dir: string) => Promise<FirstCommitEntries>>()
      .mockRejectedValueOnce(apiError("internal"))
      .mockResolvedValue(SRC_ENTRIES);
    const { user } = setup({ loadFolder });
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(await screen.findByText("Could not read this folder.")).toBeInTheDocument();
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(await screen.findByRole("treeitem", { name: /^lib,/ })).toBeInTheDocument();
    expect(loadFolder).toHaveBeenCalledTimes(2);
  });
});

describe("EntryTree with a very large folder", () => {
  it("draws only the rows near the view, but keeps the whole set for assistive technology", () => {
    const top = Array.from({ length: 5000 }, (_, index) => fileEntry(`file-${String(index).padStart(4, "0")}.txt`, 10));
    setup({ top });
    const rows = screen.getAllByRole("treeitem");
    expect(rows.length).toBeLessThan(200);
    expect(rows[0]).toHaveAttribute("aria-setsize", "5000");
  });
});

describe("EntryTree header", () => {
  it("shows what the caller puts above the rows", () => {
    setup();
    expect(screen.getByText("As of 14:03")).toBeInTheDocument();
  });

  it("works with a folder that has only folders", () => {
    setup({ top: [folderEntry("a", 1, 1)], flagged: FLAGGED });
    expect(screen.getAllByRole("treeitem")).toHaveLength(1);
  });
});
