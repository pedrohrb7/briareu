import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { CodeDiffBody } from "../../bindings/CodeDiffBody";
import type { CodeDiff } from "../../bindings/CodeDiff";
import { add, codeDiff, ctx, hunk, manyBlocksDiff, rem, textBody, textDiff, version } from "../../test/diffFixtures";
import { mockLayout } from "../../test/layout";
import { DiffViewer, type DiffViewerProps } from "./DiffViewer";

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 160, row: 16 });
});
afterEach(() => {
  restoreLayout();
});

function show(props: Partial<DiffViewerProps> & Pick<DiffViewerProps, "diff">) {
  const user = userEvent.setup();
  return { user, ...render(<DiffViewer {...props} />) };
}

const region = (): HTMLElement => screen.getByRole("region", { name: /Changes in/ });

describe("DiffViewer header (rules 31, 34, 35, 50)", () => {
  it("is a heading read with what happens to the file and its line counts", () => {
    show({ diff: textDiff("src/report/csv.ts", { added: 12, removed: 3 }) });
    expect(
      screen.getByRole("heading", { name: "src/report/csv.ts, changed, 12 lines added, 3 removed" }),
    ).toBeInTheDocument();
    expect(screen.getByText("+12")).toBeInTheDocument();
    expect(screen.getByText("-3")).toBeInTheDocument();
  });

  it("reads a single added line in the singular", () => {
    show({ diff: textDiff("a.ts", { added: 1, removed: 0 }) });
    expect(screen.getByRole("heading", { name: "a.ts, changed, 1 line added, 0 removed" })).toBeInTheDocument();
  });

  it("names added and deleted files, and takes the word of the caller (combined with your edits)", () => {
    const { rerender } = render(<DiffViewer diff={textDiff("a.ts", { change: "added" })} />);
    expect(screen.getByText("Added")).toBeInTheDocument();
    rerender(<DiffViewer diff={textDiff("a.ts", { change: "deleted" })} />);
    expect(screen.getByText("Deleted")).toBeInTheDocument();
    rerender(<DiffViewer diff={textDiff("a.ts")} what="Combined with your edits" />);
    expect(screen.getByText("Combined with your edits")).toBeInTheDocument();
  });

  it("leaves the counts out when no line diff was computed", () => {
    show({ diff: codeDiff("img.png", { kind: "binary" }, { added: null, removed: null }) });
    expect(screen.queryByText(/^\+/)).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "img.png, changed" })).toBeInTheDocument();
  });

  it("says where a renamed file comes from", () => {
    show({ diff: textDiff("src/new.ts", { change: "renamed", old_path: "src/old.ts" }) });
    expect(screen.getByText("Renamed from src/old.ts to src/new.ts")).toBeInTheDocument();
  });

  it("shows the permission line above a diff that changes content too", () => {
    show({ diff: textDiff("run.sh", { mode: { executable: true } }) });
    expect(screen.getByText("The permission changes too: becomes executable")).toBeInTheDocument();
  });

  it("shows a note above the body", () => {
    show({ diff: textDiff(), note: "Its uncommitted files are gone." });
    expect(screen.getByText("Its uncommitted files are gone.")).toBeInTheDocument();
  });
});

describe("DiffViewer text (rules 31, 37, 39, 46, 50)", () => {
  it("draws every line with its code, a sign and both numbers, and folds the unchanged runs", () => {
    show({ diff: textDiff() });
    expect(within(region()).getByText("9 unchanged lines")).toBeInTheDocument();
    expect(within(region()).getByText("5 unchanged lines")).toBeInTheDocument();
    const removed = region().querySelector('[data-kind="removed"]');
    expect(removed?.querySelector("code")?.textContent).toBe("  return rows.join(',');");
    expect(region().querySelectorAll('[data-kind="added"]')).toHaveLength(2);
    const gutters = [...(removed?.querySelectorAll("[data-gutter]") ?? [])].map((cell) => cell.textContent);
    expect(gutters).toEqual(["11", "", "-"]);
  });

  it("keeps the numbers and signs out of the accessibility tree and out of the code, so a copy takes the code only", () => {
    show({ diff: textDiff() });
    const gutters = [...region().querySelectorAll("[data-gutter]")];
    expect(gutters.length).toBeGreaterThan(0);
    expect(gutters.every((cell) => cell.getAttribute("aria-hidden") === "true")).toBe(true);
    expect([...region().querySelectorAll("code")].every((code) => !/^\s*[+-]\s/.test(code.textContent))).toBe(true);
  });

  it("reads each line with its kind and number, and each change with its position", () => {
    show({ diff: textDiff() });
    expect(region()).toHaveTextContent("Change 1 of 2, line 11. Removed, line 11:");
    expect(region()).toHaveTextContent("Added, line 11:");
    expect(region()).toHaveTextContent("Unchanged, line 10:");
    expect(region()).toHaveTextContent("Change 2 of 2, line 41. Added, line 41:");
  });

  it("tags the conflict-marker lines a markers apply would add", () => {
    show({
      diff: codeDiff("a.ts", textBody([hunk([ctx(1, 1, "x"), add(2, "<<<<<<< Briareu abc", { marker: true })])]), {
        added: 1,
        removed: 0,
      }),
    });
    const line = region().querySelector<HTMLElement>("[data-marker]");
    expect(line).toHaveTextContent("Conflict marker Briareu adds, line 2:");
    expect(within(line as HTMLElement).getByText("conflict marker")).toBeInTheDocument();
  });

  it("shows markers that were already in the file as ordinary lines (rule 37)", () => {
    show({ diff: codeDiff("a.ts", textBody([hunk([ctx(1, 1, "<<<<<<< HEAD"), add(2, "x")])])) });
    expect(region().querySelector("[data-marker]")).toBeNull();
    expect(within(region()).getByText("<<<<<<< HEAD")).toBeInTheDocument();
  });

  it("makes control and bidirectional characters visible", () => {
    show({ diff: codeDiff("a.ts", textBody([hunk([add(1, "a‮b\u0007")])])) });
    expect(screen.getByText("a<U+202E>b␇")).toBeInTheDocument();
  });

  it("tags lines whose ending alone changed and lines that were shortened", () => {
    show({
      diff: codeDiff(
        "a.ts",
        textBody([hunk([rem(1, "a", { eol_only: true }), add(1, "a", { eol_only: true }), add(2, "b", { cut: true })])], {
          lines_cut: 1,
        }),
      ),
    });
    expect(screen.getAllByText("line ending changes")).toHaveLength(2);
    expect(screen.getByText("line shortened")).toBeInTheDocument();
  });

  it("notes unreadable characters, shortened lines and a missing final newline", () => {
    show({
      diff: codeDiff(
        "a.ts",
        textBody([hunk([add(1, "a")])], { replaced_characters: 2, lines_cut: 3, new_no_final_newline: true }),
      ),
    });
    expect(screen.getByText(/Some characters cannot be shown/)).toBeInTheDocument();
    expect(screen.getByText(/3 long lines are shortened to 2,000 characters/)).toBeInTheDocument();
    expect(screen.getByText("No newline at the end of the new version")).toBeInTheDocument();
  });

  it("has no edit control: the region only scrolls, and takes focus to do it", () => {
    show({ diff: textDiff() });
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(region()).toHaveAttribute("tabindex", "0");
  });

  it("draws only the rows near the viewport of a long diff", () => {
    show({ diff: manyBlocksDiff(300) });
    const rows = region().querySelectorAll("li");
    expect(rows.length).toBeLessThan(80);
    expect(rows[0]).toHaveAttribute("aria-setsize", String(300 * 3 + 299));
  });
});

describe("DiffViewer Previous and Next change (rules 31 and 49)", () => {
  it("counts the changes, moves to the next one by button and marks it", async () => {
    const { user } = show({ diff: textDiff() });
    expect(screen.getByText("2 changes")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next change" }));
    expect(screen.getByText("Change 1 of 2")).toBeInTheDocument();
    const current = [...region().querySelectorAll("[data-current]")].map((row) => row.querySelector("code")?.textContent);
    expect(current).toEqual(["  return rows.join(',');", "  return rows.map(escape).join(',');"]);
    await user.click(screen.getByRole("button", { name: "Next change" }));
    expect(screen.getByText("Change 2 of 2")).toBeInTheDocument();
  });

  it("wraps around at the ends, and Previous from the start goes to the last change", async () => {
    const { user } = show({ diff: textDiff() });
    await user.click(screen.getByRole("button", { name: "Previous change" }));
    expect(screen.getByText("Change 2 of 2")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Next change" }));
    expect(screen.getByText("Change 1 of 2")).toBeInTheDocument();
  });

  it("answers Alt+Down and Alt+Up, and advertises them", async () => {
    const { user } = show({ diff: textDiff() });
    expect(screen.getByRole("button", { name: "Next change" })).toHaveAttribute("aria-keyshortcuts", "Alt+ArrowDown");
    expect(screen.getByRole("button", { name: "Previous change" })).toHaveAttribute("aria-keyshortcuts", "Alt+ArrowUp");
    region().focus();
    await user.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(screen.getByText("Change 1 of 2")).toBeInTheDocument();
    await user.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(screen.getByText("Change 2 of 2")).toBeInTheDocument();
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(screen.getByText("Change 1 of 2")).toBeInTheDocument();
  });

  it("scrolls to the change at once, even when it is far from the rows that are drawn", async () => {
    const { user } = show({ diff: manyBlocksDiff(100) });
    expect(region().scrollTop).toBe(0);
    await user.click(screen.getByRole("button", { name: "Previous change" }));
    expect(screen.getByText("Change 100 of 100")).toBeInTheDocument();
    expect(region().scrollTop).toBeGreaterThan(1000);
    const current = [...region().querySelectorAll("[data-current]")].map((row) => row.querySelector("code")?.textContent);
    expect(current).toEqual(["added 99"]);
  });

  it("has nothing to step through in a diff of context only", () => {
    show({ diff: codeDiff("a.ts", textBody([hunk([ctx(1, 1, "a")])])) });
    expect(screen.getByText("No changes")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Next change" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Previous change" })).toBeDisabled();
  });
});

describe("DiffViewer Show whole file (rule 31)", () => {
  it("offers the whole file when the diff says it is available, and asks for it", async () => {
    const onToggleWholeFile = vi.fn();
    const { user } = show({ diff: textDiff(), onToggleWholeFile });
    await user.click(screen.getByRole("button", { name: "Show whole file" }));
    expect(onToggleWholeFile).toHaveBeenCalledWith(true);
  });

  it("goes back to the changes from the whole file", async () => {
    const onToggleWholeFile = vi.fn();
    const diff = codeDiff("a.ts", textBody([hunk([add(1, "a")])], { whole_file: true, whole_file_available: true }));
    const { user } = show({ diff, onToggleWholeFile });
    await user.click(screen.getByRole("button", { name: "Show changes only" }));
    expect(onToggleWholeFile).toHaveBeenCalledWith(false);
  });

  it("leaves the button out when the file is over the limit, or the caller cannot reload", () => {
    const diff = codeDiff("a.ts", textBody([hunk([add(1, "a")])], { whole_file_available: false }));
    const { unmount } = show({ diff, onToggleWholeFile: vi.fn() });
    expect(screen.queryByRole("button", { name: /whole file/ })).not.toBeInTheDocument();
    unmount();
    show({ diff: textDiff() });
    expect(screen.queryByRole("button", { name: /whole file/ })).not.toBeInTheDocument();
  });
});

describe("DiffViewer files without a text diff (rules 33 to 38, 45)", () => {
  const body = (value: CodeDiffBody, overrides: Partial<CodeDiff> = {}) => show({ diff: codeDiff("f", value, overrides) });

  it("says a rename without content change", () => {
    body({ kind: "no_text_change" }, { change: "renamed", old_path: "g" });
    expect(screen.getByText("Renamed, content unchanged")).toBeInTheDocument();
  });

  it("says only the permission changed", () => {
    body({ kind: "no_text_change" }, { mode: { executable: false } });
    expect(screen.getByText("Only the permission changes: stops being executable")).toBeInTheDocument();
    expect(screen.queryByText(/The permission changes too/)).not.toBeInTheDocument();
  });

  it("says only line endings change, from one to the other", () => {
    body({ kind: "line_endings", from: "lf", to: "crlf" });
    expect(screen.getByText("Only line endings change (LF to CRLF)")).toBeInTheDocument();
  });

  it("says a binary file is not shown, with the size of each version", () => {
    body({ kind: "binary" }, { old: version(2048), new: version(5 * 1024 * 1024) });
    expect(screen.getByText("Binary file, not shown")).toBeInTheDocument();
    expect(screen.getByText("Before: 2.0 KB. After: 5.0 MB.")).toBeInTheDocument();
  });

  it("shows the target of a link before and after, never followed", () => {
    body({ kind: "symlink", old_target: "../a", new_target: "../b‮" });
    expect(screen.getByText("Symbolic link, not followed")).toBeInTheDocument();
    expect(screen.getByText("Before: ../a")).toBeInTheDocument();
    expect(screen.getByText("After: ../b<U+202E>")).toBeInTheDocument();
  });

  it("says where a submodule moves, with short commits", () => {
    body({ kind: "submodule", old_commit: "0123456789abcdef", new_commit: "fedcba9876543210" });
    expect(screen.getByText("Submodule moves from 0123456 to fedcba9")).toBeInTheDocument();
  });

  it("says the file is too large, why, and offers the folder that holds it", async () => {
    const onOpenFolder = vi.fn();
    const user = userEvent.setup();
    render(
      <DiffViewer
        diff={codeDiff(
          "big.sql",
          { kind: "too_large", reason: "version_size", old_folder: null, new_folder: { kind: "worker", worker_id: "w1" } },
          { old: version(1), new: version(3 * 1024 * 1024) },
        )}
        onOpenFolder={onOpenFolder}
      />,
    );
    expect(screen.getByText("Too large to show")).toBeInTheDocument();
    expect(screen.getByText(/A version of this file is over 1 MB\. Before: 1 byte\. After: 3\.0 MB\./)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open folder" }));
    expect(onOpenFolder).toHaveBeenCalledWith({ kind: "worker", worker_id: "w1" });
  });

  it("names each folder when the two versions are in different ones", async () => {
    const onOpenFolder = vi.fn();
    const user = userEvent.setup();
    render(
      <DiffViewer
        diff={codeDiff("big.sql", {
          kind: "too_large",
          reason: "changed_lines",
          old_folder: { kind: "user_folder" },
          new_folder: { kind: "orchestration" },
        })}
        onOpenFolder={onOpenFolder}
      />,
    );
    expect(screen.getByRole("button", { name: "Open the orchestration's folder" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open your folder" }));
    expect(onOpenFolder).toHaveBeenCalledWith({ kind: "user_folder" });
  });

  it("gives the line counts of a diff that has too many changed lines", () => {
    body(
      { kind: "too_large", reason: "changed_lines", old_folder: null, new_folder: null },
      { added: 4000, removed: 2000 },
    );
    expect(screen.getByText(/too many changed lines.*4,000 lines added, 2,000 removed/)).toBeInTheDocument();
  });

  it("leaves Open folder out without a handler", () => {
    body({ kind: "too_large", reason: "version_size", old_folder: null, new_folder: { kind: "user_folder" } });
    expect(screen.queryByRole("button", { name: /folder/ })).not.toBeInTheDocument();
  });

  it("says why the changes are unavailable, in plain words, with the core's message", () => {
    body({ kind: "unavailable", reason: "commit_missing", message: "commit abc not found" });
    expect(screen.getByText("Changes unavailable")).toBeInTheDocument();
    expect(screen.getByText("The repository no longer has the commit that holds this result.")).toBeInTheDocument();
    expect(screen.getByText("commit abc not found")).toBeInTheDocument();
  });
});

describe("DiffViewer paths (bidi spoofing)", () => {
  it("shows a U+202E in the name as a placeholder in the heading, its title and its spoken label", () => {
    show({ diff: textDiff("src/evil\u202Egnp.ts") });
    const heading = screen.getByRole("heading", { name: /^src\/evil<U\+202E>gnp\.ts, changed/ });
    expect(heading).toHaveAttribute("title", "src/evil<U+202E>gnp.ts");
    expect(heading.textContent).not.toContain("\u202E");
    expect(screen.getByRole("region", { name: "Changes in src/evil<U+202E>gnp.ts" })).toBeInTheDocument();
  });

  it("does the same for both paths of a rename", () => {
    show({ diff: textDiff("new\u202Ename.ts", { change: "renamed", old_path: "old\u202Ename.ts" }) });
    expect(document.body.textContent).not.toContain("\u202E");
    expect(screen.getByText("Renamed from old<U+202E>name.ts to new<U+202E>name.ts")).toBeInTheDocument();
  });
});
