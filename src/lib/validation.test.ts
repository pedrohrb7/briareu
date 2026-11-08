import { describe, expect, it } from "vitest";

import type { NewOrchestration } from "../bindings/NewOrchestration";
import { DEFAULT_LIMITS, errorsByField, validateNewOrchestration } from "./validation";

const valid: NewOrchestration = {
  goal: "Ship it",
  repo_path: "/repo",
  tasks: [{ title: "A", brief: "do a" }],
  allowed_commands: [],
  bypass_permissions: false,
  confirm_dirty: false,
};
const check = (patch: Partial<NewOrchestration>, limits = DEFAULT_LIMITS) =>
  validateNewOrchestration({ ...valid, ...patch }, limits);
const fields = (patch: Partial<NewOrchestration>, limits = DEFAULT_LIMITS) => check(patch, limits).map((e) => e.field);

describe("validateNewOrchestration", () => {
  it("accepts a valid input, with defaults for the optional fields", () => {
    expect(check({})).toEqual([]);
    expect(check({ concurrency: 8, model: "haiku", allowed_commands: ["npm test", "cargo"] })).toEqual([]);
    expect(check({ concurrency: null, model: null })).toEqual([]);
  });

  it("goal: non-empty after trim, at most goal_max", () => {
    expect(fields({ goal: "   " })).toEqual(["goal"]);
    expect(fields({ goal: "x".repeat(4000) })).toEqual([]);
    expect(check({ goal: "x".repeat(4001) })[0]?.message).toBe("must be at most 4000 characters");
  });

  it("counts characters like the core, not UTF-16 units", () => {
    expect(fields({ goal: "😀".repeat(4000) })).toEqual([]);
  });

  it("repo_path: non-empty", () => {
    expect(fields({ repo_path: " " })).toEqual(["repo_path"]);
  });

  it("tasks: 1 to tasks_max", () => {
    expect(fields({ tasks: [] })).toEqual(["tasks"]);
    const many = Array.from({ length: 51 }, (_, i) => ({ title: `t${String(i)}`, brief: "b" }));
    expect(fields({ tasks: many })).toEqual(["tasks"]);
    expect(fields({ tasks: many.slice(0, 50) })).toEqual([]);
  });

  it("task titles: non-empty, within title_max, unique after trim, with the core's field paths", () => {
    const tasks = [
      { title: "a", brief: "b" },
      { title: "b", brief: "b" },
      { title: "  a ", brief: "b" },
      { title: " ", brief: "b" },
      { title: "x".repeat(121), brief: "b" },
    ];
    const errors = check({ tasks });
    expect(errors.map((e) => e.field)).toEqual(["tasks[2].title", "tasks[3].title", "tasks[4].title"]);
    expect(errors[0]?.message).toBe("is the same as the title of tasks[0]; titles must be unique");
  });

  it("task briefs: non-empty and within brief_max", () => {
    const tasks = [
      { title: "a", brief: "" },
      { title: "b", brief: "x".repeat(100_001) },
      { title: "c", brief: "x".repeat(100_000) },
    ];
    expect(fields({ tasks })).toEqual(["tasks[0].brief", "tasks[1].brief"]);
  });

  it("concurrency: 1..8", () => {
    expect(fields({ concurrency: 0 })).toEqual(["concurrency"]);
    expect(fields({ concurrency: 9 })).toEqual(["concurrency"]);
    expect(fields({ concurrency: 2.5 })).toEqual(["concurrency"]);
    expect(fields({ concurrency: 1 })).toEqual([]);
  });

  it("model: non-empty when set", () => {
    expect(fields({ model: "  " })).toEqual(["model"]);
  });

  it("allowed commands: count, length, parentheses, control characters, duplicates, empty", () => {
    const errors = check({
      allowed_commands: ["npm test", "", "rm (x)", "a\u001bb", "npm test ", "x".repeat(201)],
    });
    expect(errors.map((e) => [e.field, e.message])).toEqual([
      ["allowed_commands[1]", "is empty"],
      ["allowed_commands[2]", "contains a parenthesis"],
      ["allowed_commands[3]", "contains a control character"],
      ["allowed_commands[4]", "is listed more than once"],
      ["allowed_commands[5]", "must be at most 200 characters"],
    ]);
    const tooMany = Array.from({ length: 51 }, (_, i) => `cmd${String(i)}`);
    expect(fields({ allowed_commands: tooMany })).toEqual(["allowed_commands"]);
  });

  it("reports every problem at once, in field order", () => {
    const errors = check({ goal: "", repo_path: "", tasks: [], concurrency: 0, model: " ", allowed_commands: ["("] });
    expect(errors.map((e) => e.field)).toEqual(["goal", "repo_path", "tasks", "concurrency", "model", "allowed_commands[0]"]);
  });

  it("takes the limits it is given", () => {
    const limits = { ...DEFAULT_LIMITS, tasks_max: 1, title_max: 3, concurrency: { min: 2, max: 3, default: 2 } };
    expect(
      fields(
        { tasks: [{ title: "abcd", brief: "b" }, { title: "e", brief: "b" }], concurrency: 1 },
        limits,
      ),
    ).toEqual(["tasks", "tasks[0].title", "concurrency"]);
  });
});

describe("errorsByField", () => {
  it("keeps the first message per field", () => {
    const map = errorsByField([
      { field: "goal", message: "one" },
      { field: "goal", message: "two" },
    ]);
    expect(map.get("goal")).toBe("one");
  });
});
