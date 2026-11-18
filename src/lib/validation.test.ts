import { describe, expect, it } from "vitest";

import type { NewOrchestration } from "../bindings/NewOrchestration";
import type { PlanSubtaskInput } from "../bindings/PlanSubtaskInput";
import type { PlanSubtaskView } from "../bindings/PlanSubtaskView";
import { planSubtask, planVersion, subtask } from "../test/fixtures";
import {
  DEFAULT_LIMITS,
  currentPlanOf,
  errorsByField,
  planApprovalErrors,
  progressOf,
  validateNewOrchestration,
  validatePlan,
  wouldCreateCycle,
  type CurrentPlan,
  type PlanContext,
  type Progress,
} from "./validation";

const valid: NewOrchestration = {
  goal: "Ship it",
  repo_path: "/repo",
  tasks: [{ title: "A", brief: "do a" }],
  allowed_commands: [],
  bypass_permissions: false,
  allow_git_remotes: false,
  confirm_dirty: false,
  workers_config: "isolated",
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

describe("validatePlan", () => {
  const sub = (key: string, overrides: Partial<PlanSubtaskInput> = {}): PlanSubtaskInput => ({
    key,
    title: `Title ${key}`,
    brief: `Brief ${key}`,
    depends_on: [],
    rerun: false,
    ...overrides,
  });
  const context = (overrides: Partial<PlanContext> = {}): PlanContext => ({
    providers: new Set(["claude_code"]),
    current: null,
    knownRefs: [],
    ...overrides,
  });
  const check = (subtasks: PlanSubtaskInput[], ctx = context()) => validatePlan({ subtasks }, ctx);
  const fields = (errors: { field: string }[]) => errors.map((e) => e.field);

  it("accepts a plan, an empty one included, and refuses approving an empty one", () => {
    expect(check([sub("a"), sub("b", { depends_on: ["a"] })])).toEqual([]);
    expect(check([])).toEqual([]);
    expect(planApprovalErrors({ subtasks: [] })).toEqual([
      { field: "subtasks", message: "a plan needs at least one subtask to be approved" },
    ]);
    expect(planApprovalErrors({ subtasks: [sub("a")] })).toEqual([]);
  });

  it("limits the number of subtasks", () => {
    const many = Array.from({ length: 51 }, (_, i) => sub(`k${String(i)}`));
    expect(check(many)).toContainEqual({ field: "subtasks", message: "has 51 subtasks, at most 50 are allowed" });
  });

  it("key rules with their paths", () => {
    const errors = check([sub(" "), sub("x".repeat(41)), sub("dup"), sub("dup", { title: "Other" }), sub("s9")]);
    expect(errors).toEqual([
      { field: "subtasks[0].key", message: "must not be empty" },
      { field: "subtasks[1].key", message: "must be at most 40 characters" },
      { field: "subtasks[3].key", message: "is the same as the key of subtasks[2]; keys must be unique" },
      {
        field: "subtasks[4].key",
        message: "`s9` looks like a subtask ref but names no subtask of the plan; use a different key for a new subtask",
      },
    ]);
    expect(check([sub("s2")], context({ knownRefs: ["s2"] }))).toEqual([]);
  });

  it("title, brief, provider and model rules", () => {
    const errors = check([
      sub("a", { title: "Same", brief: "" }),
      sub("b", { title: "Same", provider: "gemini", model: "m".repeat(201) }),
      sub("c", { title: "t".repeat(121) }),
    ]);
    expect(errors).toEqual([
      { field: "subtasks[0].brief", message: "must not be empty" },
      { field: "subtasks[1].title", message: "is the same as the title of subtasks[0]; titles must be unique" },
      { field: "subtasks[1].provider", message: "unavailable provider `gemini`" },
      { field: "subtasks[1].model", message: "must be at most 200 characters" },
      { field: "subtasks[2].title", message: "must be at most 120 characters" },
    ]);
    expect(check([sub("a", { title: " " })])).toEqual([{ field: "subtasks[0].title", message: "must not be empty" }]);
    expect(check([sub("a", { provider: " " })])).toEqual([]);
    expect(check([sub("a", { provider: "gemini" })], context({ providers: null }))).toEqual([]);
  });

  it("dependency rules", () => {
    const errors = check([
      sub("a", { depends_on: ["a", "zzz", "b", "b"] }),
      sub("b"),
    ]);
    expect(errors).toEqual([
      { field: "subtasks[0].depends_on[0]", message: "a subtask cannot depend on itself" },
      { field: "subtasks[0].depends_on[1]", message: "`zzz` is not the key of a subtask of this plan" },
      { field: "subtasks[0].depends_on[3]", message: "`b` is listed twice" },
    ]);
  });

  it("reports cycles of length 2 and 5 on every member, not their hangers-on", () => {
    const two = check([sub("a", { depends_on: ["b"] }), sub("b", { depends_on: ["a"] }), sub("c", { depends_on: ["a"] })]);
    expect(fields(two)).toEqual(["subtasks[0].depends_on[0]", "subtasks[1].depends_on[0]"]);
    expect(two[0]?.message).toBe("`a` and `b` depend on each other, directly or through other subtasks: dependency cycle");
    const keys = ["a", "b", "c", "d", "e"];
    const five = check(keys.map((key, i) => sub(key, { depends_on: [keys[(i + 1) % 5] ?? ""] })));
    expect(five).toHaveLength(5);
    expect(check([sub("a"), sub("b", { depends_on: ["a"] }), sub("c", { depends_on: ["a", "b"] })])).toEqual([]);
  });

  it("reports every problem at once", () => {
    expect(check([sub("", { title: "" }), sub("b", { brief: "" })]).length).toBeGreaterThanOrEqual(3);
  });

  describe("a replan", () => {
    const planned = (ref: string, overrides: Partial<PlanSubtaskView> = {}): PlanSubtaskView => ({
      ref,
      title: `Title ${ref}`,
      brief: `Brief ${ref}`,
      brief_truncated: false,
      provider: "claude_code",
      model: null,
      depends_on: [],
      rerun: false,
      ...overrides,
    });
    const current: CurrentPlan = {
      subtasks: [planned("s1"), planned("s2", { depends_on: ["s1"] }), planned("s3")],
      progress: new Map<string, Progress>([
        ["s1", "accepted"],
        ["s2", "ended_unaccepted"],
        ["s3", "not_ended"],
      ]),
    };
    const ctx = context({ current, knownRefs: ["s1", "s2", "s3"] });
    const same = () => [
      sub("s1", { title: "Title s1", brief: "Brief s1" }),
      sub("s2", { title: "Title s2", brief: "Brief s2", depends_on: ["s1"] }),
      sub("s3", { title: "Title s3", brief: "Brief s3" }),
    ];

    it("accepts an unchanged plan, and moving an accepted subtask", () => {
      expect(check(same(), ctx)).toEqual([]);
      expect(check(same().reverse().map((s) => ({ ...s, depends_on: s.depends_on })), ctx)).toEqual([]);
    });

    it("refuses removing or changing an accepted subtask", () => {
      expect(check(same().slice(1).map((s) => ({ ...s, depends_on: [] })), ctx)).toContainEqual({
        field: "subtasks",
        message: 'the accepted subtask s1 "Title s1" must stay in the plan, unchanged',
      });
      const changed = same();
      changed[0] = sub("s1", { title: "New", brief: "Brief s1", model: "opus" });
      expect(check(changed, ctx)).toEqual([
        { field: "subtasks[0].title", message: "s1 is accepted and cannot be changed" },
        { field: "subtasks[0].model", message: "s1 is accepted and cannot be changed" },
      ]);
    });

    it("allows rerun only on an ended, unaccepted subtask of the current plan", () => {
      const rerun = (key: string) => check([...same().filter((s) => s.key !== key), sub(key, { title: `Title ${key}`, brief: `Brief ${key}`, rerun: true, depends_on: key === "s2" ? ["s1"] : [] })], ctx).map((e) => e.message);
      expect(rerun("s2")).toEqual([]);
      expect(rerun("s1")).toContain("`s1` is already accepted; it cannot run again");
      expect(rerun("s3")).toContain("`s3` has not ended; only an ended, unaccepted subtask can run again");
      expect(check([sub("n", { rerun: true })], context()).map((e) => e.message)).toEqual([
        "only a subtask of the current plan that ended without being accepted can run again",
      ]);
    });
  });

  it("derives the current plan and its progress from the store's rows", () => {
    const approved = planVersion("o1", 1, [planSubtask("s1"), planSubtask("s2")], { status: "approved" });
    const pending = planVersion("o1", 2, [planSubtask("s1")], { status: "pending" });
    const current = currentPlanOf([approved, pending], [
      subtask("s1", { status: "accepted" }),
      subtask("s2", { status: "failed" }),
      subtask("s3", { status: "removed" }),
    ]);
    expect(current?.subtasks).toBe(approved.subtasks);
    expect([...(current?.progress ?? [])]).toEqual([["s1", "accepted"], ["s2", "ended_unaccepted"]]);
    expect(currentPlanOf([pending], [])).toBeNull();
    expect(progressOf(subtask("s1", { status: "active" }))).toBe("not_ended");
  });

  it("tells whether a dependency would close a cycle", () => {
    const plan = { subtasks: [sub("a"), sub("b", { depends_on: ["a"] }), sub("c", { depends_on: ["b"] })] };
    expect(wouldCreateCycle(plan, "a", "c")).toBe(true);
    expect(wouldCreateCycle(plan, "a", "a")).toBe(true);
    expect(wouldCreateCycle(plan, "c", "a")).toBe(false);
    expect(wouldCreateCycle(plan, "b", "c")).toBe(true);
  });
});
