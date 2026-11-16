import { describe, expect, it } from "vitest";

import type { CodeDiffBody } from "../../bindings/CodeDiffBody";
import type { FolderRef } from "../../bindings/FolderRef";
import { add, codeDiff, ctx, hunk, manyBlocksDiff, rem, textBody, textDiff, type TextBody } from "../../test/diffFixtures";
import { buildTextModel, folderRefs, modeInHeader, stepBlock, visibleText } from "./diffModel";

const bodyOf = (diff: ReturnType<typeof textDiff>): TextBody => {
  if (diff.body.kind !== "text") {
    throw new Error("not a text diff");
  }
  return diff.body;
};

describe("buildTextModel", () => {
  it("makes a row per line, a fold row for the hidden lines before a hunk and after the last one", () => {
    const model = buildTextModel(bodyOf(textDiff()));
    expect(model.rows.map((row) => (row.kind === "fold" ? row.label : row.kind === "line" ? row.line.text : row.text))).toEqual([
      "9 unchanged lines",
      "export function format(rows) {",
      "  return rows.join(',');",
      "  return rows.map(escape).join(',');",
      "}",
      "27 unchanged lines",
      "function escape(cell) {",
      "  // quotes are doubled",
      "  return cell;",
      "5 unchanged lines",
    ]);
  });

  it("says one unchanged line in the singular", () => {
    const model = buildTextModel(textBody([hunk([add(1, "x")], { folded_before: 1 })]));
    expect(model.rows[0]).toMatchObject({ kind: "fold", label: "1 unchanged line" });
  });

  it("finds a change block as a run of added and removed lines, and splits blocks at context and folds", () => {
    const model = buildTextModel(bodyOf(textDiff()));
    expect(model.blocks).toEqual([2, 7]);
    const lines = model.rows.filter((row) => row.kind === "line");
    expect(lines.map((row) => row.block)).toEqual([null, 0, 0, null, null, 1, null]);
    expect(lines.filter((row) => row.firstOfBlock).map((row) => row.line.text)).toEqual([
      "  return rows.join(',');",
      "  // quotes are doubled",
    ]);
    expect(lines.filter((row) => row.lastOfBlock).map((row) => row.line.text)).toEqual([
      "  return rows.map(escape).join(',');",
      "  // quotes are doubled",
    ]);
  });

  it("keeps two changes apart when only a fold lies between them", () => {
    const model = buildTextModel(textBody([hunk([add(1, "a")]), hunk([add(50, "b")], { folded_before: 48 })]));
    expect(model.blocks).toHaveLength(2);
  });

  it("announces a block with its position and its lines, and says what each line is", () => {
    const model = buildTextModel(bodyOf(textDiff()));
    const lines = model.rows.filter((row) => row.kind === "line");
    expect(lines.map((row) => row.spoken)).toEqual([
      "Unchanged, line 10:",
      "Removed, line 11:",
      "Added, line 11:",
      "Unchanged, line 12:",
      "Unchanged, line 40:",
      "Added, line 41:",
      "Unchanged, line 42:",
    ]);
    expect(lines[1]?.blockSpoken).toBe("Change 1 of 2, line 11");
    expect(lines[5]?.blockSpoken).toBe("Change 2 of 2, line 41");
    expect(lines[2]?.blockSpoken).toBeNull();
  });

  it("reads a marker line as a conflict marker Briareu adds, with its tag", () => {
    const model = buildTextModel(textBody([hunk([add(48, "<<<<<<< Briareu abc", { marker: true })])]));
    expect(model.rows[0]).toMatchObject({ spoken: "Conflict marker Briareu adds, line 48:", tags: ["conflict marker"] });
  });

  it("tags a line whose ending alone changed and a line that was cut", () => {
    const model = buildTextModel(
      textBody([hunk([rem(1, "a", { eol_only: true }), add(1, "a", { eol_only: true }), add(2, "long", { cut: true })])]),
    );
    const tags = model.rows.map((row) => (row.kind === "line" ? row.tags : []));
    expect(tags).toEqual([["line ending changes"], ["line ending changes"], ["line shortened"]]);
  });

  it("adds a note for each side that has no final newline, after the last fold", () => {
    const model = buildTextModel(
      textBody([hunk([ctx(1, 1, "a")])], { folded_after: 3, old_no_final_newline: true, new_no_final_newline: true }),
    );
    expect(model.rows.slice(1).map((row) => (row.kind === "fold" ? row.label : row.kind === "note" ? row.text : ""))).toEqual([
      "3 unchanged lines",
      "No newline at the end of the old version",
      "No newline at the end of the new version",
    ]);
  });

  it("measures the longest displayed line", () => {
    const model = buildTextModel(textBody([hunk([add(1, "ab"), add(2, "abcdef"), add(3, "abc")])]));
    expect(model.maxChars).toBe(6);
  });

  it("counts a tab as 4 columns and a wide character as 2 when measuring", () => {
    expect(buildTextModel(textBody([hunk([add(1, "\t\tab")])])).maxChars).toBe(10);
    expect(buildTextModel(textBody([hunk([add(1, "日本語")])])).maxChars).toBe(6);
    expect(buildTextModel(textBody([hunk([add(1, "ａｂ"), add(2, "abc")])])).maxChars).toBe(4);
  });

  it("has no block in a diff of context only", () => {
    expect(buildTextModel(textBody([hunk([ctx(1, 1, "a")])])).blocks).toEqual([]);
  });
});

describe("stepBlock", () => {
  it("starts at the first block for Next and the last for Previous", () => {
    expect(stepBlock(null, 5, 1)).toBe(0);
    expect(stepBlock(null, 5, -1)).toBe(4);
  });

  it("moves one block and wraps at the ends", () => {
    expect(stepBlock(1, 5, 1)).toBe(2);
    expect(stepBlock(4, 5, 1)).toBe(0);
    expect(stepBlock(0, 5, -1)).toBe(4);
  });

  it("has nowhere to go without blocks", () => {
    expect(stepBlock(null, 0, 1)).toBeNull();
    expect(buildTextModel(bodyOf(manyBlocksDiff(3))).blocks).toHaveLength(3);
  });
});

describe("visibleText", () => {
  it("keeps ordinary text, tabs and non-Latin characters as they are", () => {
    expect(visibleText("\tconst nome = 'ação';")).toBe("\tconst nome = 'ação';");
  });

  it("shows control characters as their pictures", () => {
    expect(visibleText("a\u0000b\u001bc\rd\u007f")).toBe("a␀b␛c␍d␡");
  });

  it("shows bidirectional, zero-width and C1 characters by their code", () => {
    expect(visibleText("a‮b")).toBe("a<U+202E>b");
    expect(visibleText("a​b﻿c\u0085")).toBe("a<U+200B>b<U+FEFF>c<U+0085>");
  });
});

describe("folders and the permission line", () => {
  const tooLarge = (oldFolder: FolderRef | null, newFolder: FolderRef | null): Extract<CodeDiffBody, { kind: "too_large" }> => ({
    kind: "too_large",
    reason: "version_size",
    old_folder: oldFolder,
    new_folder: newFolder,
  });

  it("lists the distinct folders, the one after the change first", () => {
    expect(folderRefs(tooLarge({ kind: "user_folder" }, { kind: "worker", worker_id: "w1" }))).toEqual([
      { kind: "worker", worker_id: "w1" },
      { kind: "user_folder" },
    ]);
    expect(folderRefs(tooLarge({ kind: "user_folder" }, { kind: "user_folder" }))).toEqual([{ kind: "user_folder" }]);
    expect(folderRefs(tooLarge(null, null))).toEqual([]);
  });

  it("puts the permission line in the header unless it is the whole message of the body", () => {
    const mode = { executable: true };
    expect(modeInHeader(codeDiff("a", { kind: "no_text_change" }, { mode }))).toBe(false);
    expect(modeInHeader(codeDiff("a", { kind: "no_text_change" }, { mode, change: "renamed" }))).toBe(true);
    expect(modeInHeader(textDiff("a", { mode }))).toBe(true);
    expect(modeInHeader(textDiff("a"))).toBe(false);
  });
});
