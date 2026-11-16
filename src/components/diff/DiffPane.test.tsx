import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiCallError } from "../../lib/transport";
import { textDiff } from "../../test/diffFixtures";
import { mockLayout } from "../../test/layout";
import type { DiffFileItem } from "./DiffFileList";
import { DiffPane, type DiffPaneProps, type FileDiffResult } from "./DiffPane";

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

const files: DiffFileItem[] = [
  { path: "src/a.ts", kind: "modified" },
  { path: "src/b.ts", kind: "added" },
];

const result = (path: string, extra: Partial<FileDiffResult> = {}): FileDiffResult => ({ diff: textDiff(path), ...extra });

function show(props: Partial<DiffPaneProps> = {}) {
  const load = vi.fn<DiffPaneProps["load"]>((path) => Promise.resolve(result(path)));
  const user = userEvent.setup();
  const view = render(<DiffPane listLabel="Files" files={files} load={load} layout="side" {...props} />);
  return { user, load, ...view };
}

describe("DiffPane side by side (rules 48 and 49)", () => {
  it("selects no file at first and loads nothing", () => {
    const { load } = show();
    expect(screen.getByText("Select a file to see its changes")).toBeInTheDocument();
    expect(load).not.toHaveBeenCalled();
  });

  it("shows no file when a new file list no longer holds the one that was shown", async () => {
    const { user, rerender, load } = show();
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    await screen.findByRole("heading", { name: /^src\/a\.ts/ });
    rerender(<DiffPane listLabel="Files" files={files.slice(1)} load={load} layout="side" />);
    expect(screen.getByText("Select a file to see its changes")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: /^src\/a\.ts/ })).toBeNull();
  });

  it("shows a file on a click and moves focus to its diff", async () => {
    const { user, load } = show();
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByRole("heading", { name: /^src\/a\.ts/ })).toBeInTheDocument();
    expect(load).toHaveBeenCalledWith("src/a.ts", false);
    expect(screen.getByRole("region", { name: "Changes in src/a.ts" })).toHaveFocus();
  });

  it("shows the file the cursor is on with Enter, and Escape returns to the list without leaving the dialog", async () => {
    const outer = vi.fn();
    const user = userEvent.setup();
    render(
      <div
        onKeyDown={(event) => {
          outer(event.key);
        }}
      >
        <DiffPane listLabel="Files" files={files} load={(path) => Promise.resolve(result(path))} layout="side" />
      </div>,
    );
    await user.tab();
    await user.keyboard("{ArrowDown}{Enter}");
    expect(await screen.findByRole("heading", { name: /^src\/b\.ts/ })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Changes in src/b.ts" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("listbox", { name: "Files" })).toHaveFocus();
    expect(outer).not.toHaveBeenCalledWith("Escape");
    await user.keyboard("{Escape}");
    expect(outer).toHaveBeenCalledWith("Escape");
  });

  it("opens on the file it was given", async () => {
    show({ initialPath: "src/b.ts" });
    expect(await screen.findByRole("heading", { name: /^src\/b\.ts/ })).toBeInTheDocument();
  });

  it("shows the loading state after a moment, with a status", async () => {
    show({ initialPath: "src/a.ts", load: () => new Promise(() => undefined) });
    expect(await screen.findByRole("status")).toHaveTextContent("Loading the changes");
  });

  it("shows the reason of an error and loads again on Try again", async () => {
    const load = vi
      .fn<DiffPaneProps["load"]>()
      .mockRejectedValueOnce(new ApiCallError({ code: "git_timeout", message: "git took too long", fields: [], details: null }))
      .mockResolvedValueOnce(result("src/a.ts"));
    const { user } = show({ load, initialPath: "src/a.ts" });
    expect(await screen.findByText("The changes could not be loaded.")).toBeInTheDocument();
    expect(screen.getByText("git took too long")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: /^src\/a\.ts/ })).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("says an expired preview must be refreshed, and offers Refresh", async () => {
    const onRefresh = vi.fn();
    const load = vi.fn(() =>
      Promise.reject(new ApiCallError({ code: "preview_expired", message: "expired", fields: [], details: null })),
    );
    const { user } = show({ load, initialPath: "src/a.ts", onRefresh });
    expect(await screen.findByText(/out of date/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(onRefresh).toHaveBeenCalled();
  });

  it("asks for the whole file and back", async () => {
    const { user, load } = show({ initialPath: "src/a.ts" });
    await user.click(await screen.findByRole("button", { name: "Show whole file" }));
    expect(load).toHaveBeenLastCalledWith("src/a.ts", true);
    await screen.findByRole("heading", { name: /^src\/a\.ts/ });
  });

  it("passes a note and a header word of the result to the viewer", async () => {
    show({
      initialPath: "src/a.ts",
      load: (path) => Promise.resolve(result(path, { what: "Combined with your edits", note: "A note." })),
    });
    expect(await screen.findByText("Combined with your edits")).toBeInTheDocument();
    expect(screen.getByText("A note.")).toBeInTheDocument();
  });

  it("shows the list header and the empty message", () => {
    show({ files: [], listHeader: <p>As of 14:05</p>, empty: "Nothing to see." });
    expect(screen.getByText("As of 14:05")).toBeInTheDocument();
    expect(screen.getByText("Nothing to see.")).toBeInTheDocument();
  });
});

describe("DiffPane stacked (the worker panel)", () => {
  it("shows the list first, then the file with Back to files, and Back returns focus to the list", async () => {
    const { user } = show({ layout: "stacked" });
    expect(screen.queryByRole("button", { name: "Back to files" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: /src\/a\.ts/ }));
    expect(await screen.findByRole("heading", { name: /^src\/a\.ts/ })).toBeInTheDocument();
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Back to files" }));
    expect(screen.getByRole("listbox", { name: "Files" })).toHaveFocus();
  });

  it("returns to the list on Escape from the diff", async () => {
    const { user } = show({ layout: "stacked", initialPath: "src/a.ts" });
    await screen.findByRole("heading", { name: /^src\/a\.ts/ });
    screen.getByRole("button", { name: "Next change" }).focus();
    await user.keyboard("{Escape}");
    expect(screen.getByRole("listbox", { name: "Files" })).toHaveFocus();
  });
});
