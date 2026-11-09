import { describe, expect, it } from "vitest";

import { planSubtask, planVersion } from "../../test/fixtures";
import { applyAction, countEdits, dependencyLabel, diffAgainst, errorsByRow, rowsOf, toPlanInput, type DraftRow } from "./draft";

const base = (): DraftRow[] =>
  rowsOf(
    planVersion("o1", 1, [
      planSubtask("s1", { title: "One", model: "claude-sonnet-5-5" }),
      planSubtask("s2", { title: "Two" }),
      planSubtask("s3", { title: "Three", depends_on: ["s1", "s2"] }),
    ]),
  );

describe("toPlanInput", () => {
  it("writes the rows as the core takes them: trimmed titles, blank models as none", () => {
    const rows = base().map((row) => (row.key === "s2" ? { ...row, title: "  Two  ", model: "   " } : row));
    expect(toPlanInput(rows).subtasks[1]).toEqual({ key: "s2", title: "Two", brief: "Brief of s2", provider: "claude_code", model: null, depends_on: [], rerun: false });
    expect(toPlanInput(rows).subtasks[0]?.model).toBe("claude-sonnet-5-5");
  });

  it("keeps the leader's rerun and the order of the rows", () => {
    const rows = rowsOf(planVersion("o1", 2, [planSubtask("s2", { rerun: true }), planSubtask("s1")]));
    expect(toPlanInput(rows).subtasks.map((one) => [one.key, one.rerun])).toEqual([["s2", true], ["s1", false]]);
  });
});

describe("applyAction", () => {
  it("edits one field of one row", () => {
    const rows = applyAction(base(), { type: "edit", key: "s2", field: "brief", value: "New" });
    expect(rows.map((row) => row.brief)).toEqual(["Brief of s1", "New", "Brief of s3"]);
  });

  it("adds a row with no ref at the end, with the provider given", () => {
    const rows = applyAction(base(), { type: "add", key: "new-1", provider: "claude_code" });
    expect(rows.at(-1)).toEqual({ key: "new-1", ref: null, title: "", brief: "", provider: "claude_code", model: "", dependsOn: [], rerun: false });
  });

  it("removes a row and the dependencies on it", () => {
    const rows = applyAction(base(), { type: "remove", key: "s1" });
    expect(rows.map((row) => row.key)).toEqual(["s2", "s3"]);
    expect(rows[1]?.dependsOn).toEqual(["s2"]);
  });

  it("swaps a row with its neighbour and ignores a move past an end", () => {
    expect(applyAction(base(), { type: "move", key: "s1", offset: 1 }).map((row) => row.key)).toEqual(["s2", "s1", "s3"]);
    expect(applyAction(base(), { type: "move", key: "s1", offset: -1 }).map((row) => row.key)).toEqual(["s1", "s2", "s3"]);
    expect(applyAction(base(), { type: "move", key: "s3", offset: 1 }).map((row) => row.key)).toEqual(["s1", "s2", "s3"]);
  });

  it("adds a dependency once and removes it", () => {
    const added = applyAction(applyAction(base(), { type: "depend", key: "s2", on: "s1" }), { type: "depend", key: "s2", on: "s1" });
    expect(added[1]?.dependsOn).toEqual(["s1"]);
    expect(applyAction(added, { type: "undepend", key: "s2", on: "s1" })[1]?.dependsOn).toEqual([]);
  });
});

describe("countEdits", () => {
  it("is zero for the rows as they came, and for a change typed back", () => {
    expect(countEdits(base(), base())).toBe(0);
    const typed = applyAction(applyAction(base(), { type: "edit", key: "s1", field: "title", value: "One!" }), { type: "edit", key: "s1", field: "title", value: "One" });
    expect(countEdits(base(), typed)).toBe(0);
  });

  it("counts a changed row once however many fields changed", () => {
    let rows = applyAction(base(), { type: "edit", key: "s1", field: "title", value: "A" });
    rows = applyAction(rows, { type: "edit", key: "s1", field: "brief", value: "B" });
    expect(countEdits(base(), rows)).toBe(1);
  });

  it("counts additions, removals and a reorder", () => {
    expect(countEdits(base(), applyAction(base(), { type: "add", key: "new-1", provider: "claude_code" }))).toBe(1);
    expect(countEdits(base(), applyAction(base(), { type: "remove", key: "s3" }))).toBe(1);
    expect(countEdits(base(), applyAction(base(), { type: "move", key: "s1", offset: 1 }))).toBe(1);
  });

  it("does not count a reorder just because a row was removed", () => {
    const removed = applyAction(base(), { type: "remove", key: "s2" });
    // s3 lost its dependency on s2: one removal, one changed row.
    expect(countEdits(base(), removed)).toBe(2);
  });
});

describe("diffAgainst", () => {
  const basis = () => planVersion("o1", 1, [planSubtask("s1", { title: "One" }), planSubtask("s2", { title: "Two" }), planSubtask("s3", { title: "Three", depends_on: ["s1"] })]).subtasks;

  it("finds nothing in rows that are the basis", () => {
    expect(diffAgainst(basis(), rowsOf(planVersion("o1", 2, basis())))).toEqual({ added: [], removed: [], changed: [], rerun: [] });
  });

  it("reports added, removed and changed fields by ref", () => {
    let rows = rowsOf(planVersion("o1", 2, basis()));
    rows = applyAction(rows, { type: "edit", key: "s1", field: "title", value: "Uno" });
    rows = applyAction(rows, { type: "edit", key: "s1", field: "brief", value: "New brief" });
    rows = applyAction(rows, { type: "edit", key: "s2", field: "model", value: "claude-haiku-5-5" });
    rows = applyAction(rows, { type: "depend", key: "s1", on: "s2" });
    rows = applyAction(rows, { type: "remove", key: "s3" });
    rows = applyAction(rows, { type: "add", key: "new-1", provider: "claude_code" });
    rows = applyAction(rows, { type: "edit", key: "new-1", field: "title", value: "Fresh" });
    const diff = diffAgainst(basis(), rows);
    expect(diff.added).toEqual([{ ref: "new-1", title: "Fresh" }]);
    expect(diff.removed).toEqual([{ ref: "s3", title: "Three" }]);
    expect(diff.changed).toEqual([
      { ref: "s1", title: "Uno", fields: ["title", "brief", "depends_on"] },
      { ref: "s2", title: "Two", fields: ["model"] },
    ]);
  });

  it("reports a reordered subtask as a change of position, and a rerun", () => {
    const moved = applyAction(rowsOf(planVersion("o1", 2, basis())), { type: "move", key: "s1", offset: 1 });
    expect(diffAgainst(basis(), moved).changed.map((change) => [change.ref, change.fields])).toEqual([
      ["s2", ["position"]],
      ["s1", ["position"]],
    ]);
    const again = rowsOf(planVersion("o1", 2, [planSubtask("s1", { title: "One", rerun: true }), ...basis().slice(1)]));
    expect(diffAgainst(basis(), again).rerun).toEqual([{ ref: "s1", title: "One" }]);
  });
});

describe("dependencyLabel", () => {
  it("is the position in a plan and the ref in a replan, the title for a row without one", () => {
    const rows = applyAction(base(), { type: "add", key: "new-1", provider: "claude_code" }).map((row) => (row.key === "new-1" ? { ...row, title: "Fresh" } : row));
    expect(dependencyLabel(rows, "s2", "plan")).toBe("2");
    expect(dependencyLabel(rows, "s2", "replan")).toBe("s2");
    expect(dependencyLabel(rows, "new-1", "replan")).toBe("Fresh");
    expect(dependencyLabel(rows, "gone", "plan")).toBe("gone");
  });
});

describe("errorsByRow", () => {
  it("puts each message on its row and field, and the rest on the plan", () => {
    const errors = errorsByRow(
      [
        { field: "subtasks[1].title", message: "a" },
        { field: "subtasks[1].title", message: "a second one for the same field" },
        { field: "subtasks[1].brief", message: "b" },
        { field: "subtasks[2].depends_on[0]", message: "c" },
        { field: "subtasks[2].provider", message: "d" },
        { field: "subtasks[9].title", message: "no such row" },
        { field: "subtasks", message: "e" },
      ],
      3,
    );
    expect(errors.rows[1]).toEqual({ title: "a", brief: "b", dependencies: [], other: [] });
    expect(errors.rows[2]).toEqual({ dependencies: ["c"], other: ["d"] });
    expect(errors.rows[0]).toEqual({ dependencies: [], other: [] });
    expect(errors.plan).toEqual(["no such row", "e"]);
  });
});
