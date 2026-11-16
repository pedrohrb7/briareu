import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, describe, expect, it, vi } from "vitest";

import { DiffFileList, type DiffFileItem } from "./DiffFileList";

beforeAll(() => {
  // jsdom has no scrollIntoView.
  Element.prototype.scrollIntoView = vi.fn();
});

const files: DiffFileItem[] = [
  { path: "src/a.ts", kind: "added" },
  { path: "src/b.ts", kind: "modified" },
  { path: "src/new.ts", oldPath: "src/old.ts", kind: "renamed" },
  { path: "src/d.ts", kind: "deleted" },
];

function show(overrides: Partial<Parameters<typeof DiffFileList>[0]> = {}) {
  const onOpen = vi.fn();
  const user = userEvent.setup();
  render(<DiffFileList label="Files" files={files} selected={null} onOpen={onOpen} {...overrides} />);
  return { user, onOpen, list: screen.getByRole("listbox", { name: "Files" }) };
}

describe("DiffFileList (rule 49)", () => {
  it("is one tab stop: the list, never its options", async () => {
    const { user, list } = show();
    expect(screen.getAllByRole("option")).toHaveLength(4);
    expect(screen.getAllByRole("option").every((option) => !option.hasAttribute("tabindex"))).toBe(true);
    await user.tab();
    expect(list).toHaveFocus();
    await user.tab();
    expect(list).not.toHaveFocus();
  });

  it("moves the active option with Up, Down, Home and End, without wrapping", async () => {
    const { user, list } = show();
    const active = (): string | null => list.getAttribute("aria-activedescendant");
    const ids = screen.getAllByRole("option").map((option) => option.id);
    await user.tab();
    expect(active()).toBe(ids[0]);
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(active()).toBe(ids[2]);
    await user.keyboard("{End}{ArrowDown}");
    expect(active()).toBe(ids[3]);
    await user.keyboard("{Home}{ArrowUp}");
    expect(active()).toBe(ids[0]);
  });

  it("shows the file on Enter and on a click, not when the arrows move", async () => {
    const { user, onOpen } = show();
    await user.tab();
    await user.keyboard("{ArrowDown}");
    expect(onOpen).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(onOpen).toHaveBeenCalledWith("src/b.ts");
    await user.click(screen.getByRole("option", { name: /src\/d\.ts/ }));
    expect(onOpen).toHaveBeenLastCalledWith("src/d.ts");
  });

  it("starts on the selected file and marks it", async () => {
    const { user, list } = show({ selected: "src/new.ts" });
    expect(screen.getByRole("option", { name: /src\/new\.ts/ })).toHaveAttribute("aria-selected", "true");
    await user.tab();
    expect(list.getAttribute("aria-activedescendant")).toBe(screen.getAllByRole("option")[2]?.id);
  });

  it("reads what happened to each file, and a rename with both names", () => {
    show();
    expect(screen.getByRole("option", { name: /Added.*src\/a\.ts/ })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /Renamed from src\/old\.ts to src\/new\.ts/ })).toBeInTheDocument();
  });

  it("keeps the file name apart from its folder so the folder shrinks first", () => {
    show();
    expect(screen.getByTitle("src/a.ts").querySelectorAll("span")).toHaveLength(2);
    expect(screen.getByTitle("src/a.ts")).toHaveTextContent("src/a.ts");
  });

  it("shows a heading with the count where a group starts, and a caption under a path", () => {
    show({
      files: [
        { path: "a", kind: "added", group: "Added" },
        { path: "b", kind: "added", group: "Added", caption: "Both sides changed the same lines" },
        { path: "c", kind: "conflict", group: "Conflicts" },
      ],
    });
    expect(screen.getByText("Added", { selector: "div" })).toHaveTextContent("Added 2");
    expect(screen.getByText("Conflicts", { selector: "div" })).toHaveTextContent("Conflicts 1");
    expect(screen.getByText("Both sides changed the same lines")).toBeInTheDocument();
  });

  it("stays valid with no files", () => {
    show({ files: [] });
    expect(screen.getByRole("listbox", { name: "Files" })).not.toHaveAttribute("aria-activedescendant");
  });
});

describe("DiffFileList paths (bidi spoofing)", () => {
  const spoofed = "src/evil\u202Egnp.ts";
  const shown = "src/evil<U+202E>gnp.ts";

  it("draws a bidirectional control as a placeholder in the row and its title", () => {
    show({ files: [{ path: spoofed, kind: "added" }] });
    const option = screen.getByRole("option");
    expect(option).toHaveTextContent(shown);
    expect(option.textContent).not.toContain("\u202E");
    expect(option.querySelector("[title]")).toHaveAttribute("title", shown);
  });

  it("does the same for both paths of a rename, and for its spoken note", () => {
    show({ files: [{ path: spoofed, oldPath: "old\u202Ename.ts", kind: "renamed" }] });
    const option = screen.getByRole("option");
    expect(option.textContent).not.toContain("\u202E");
    expect(option).toHaveTextContent("Renamed from old<U+202E>name.ts to src/evil<U+202E>gnp.ts");
  });
});
