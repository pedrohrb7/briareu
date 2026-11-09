import { describe, expect, it } from "vitest";

import type { NeedsUser } from "../bindings/NeedsUser";
import { planVersion } from "../test/fixtures";
import { isReplan, newNeedsItems, needsKeys } from "./needsYou";

const none: NeedsUser = { plan_version: null, questions: [], review: null, leader_action: null };

describe("needsKeys", () => {
  it("orders leader, plan, questions oldest first, summary", () => {
    const keys = needsKeys({ plan_version: 2, questions: ["q1", "q3"], review: "sum1", leader_action: "resume" });
    expect(keys.map((k) => k.key)).toEqual(["leader:resume", "plan:2", "question:q1", "question:q3", "summary:sum1"]);
  });

  it("is empty when nothing waits", () => {
    expect(needsKeys(none)).toEqual([]);
  });
});

describe("newNeedsItems", () => {
  it("lists what the next value has and the previous one did not", () => {
    const before: NeedsUser = { ...none, questions: ["q1"] };
    const after: NeedsUser = { ...none, plan_version: 2, questions: ["q1", "q2"] };
    expect(newNeedsItems(before, after).map((k) => k.key)).toEqual(["plan:2", "question:q2"]);
  });

  it("treats a replan version, an answered question and a repeated reading correctly", () => {
    const before: NeedsUser = { ...none, plan_version: 1, questions: ["q1"] };
    expect(newNeedsItems(before, before)).toEqual([]);
    expect(newNeedsItems(before, { ...none, plan_version: 3 }).map((k) => k.key)).toEqual(["plan:3"]);
    expect(newNeedsItems(before, none)).toEqual([]);
  });

  it("notifies for a leader that stops again after being restarted", () => {
    const stopped: NeedsUser = { ...none, leader_action: "restart" };
    expect(newNeedsItems(none, stopped)).toHaveLength(1);
    expect(newNeedsItems(stopped, none)).toEqual([]);
    expect(newNeedsItems(none, stopped)).toHaveLength(1);
  });

  it("counts everything as new when nothing was known", () => {
    expect(newNeedsItems(null, { ...none, review: "s" })).toHaveLength(1);
  });
});

describe("isReplan", () => {
  const first = planVersion("o1", 1, [], { status: "approved" });
  const second = planVersion("o1", 2, [], { status: "pending", based_on: 1 });
  const retry = planVersion("o1", 2, [], { status: "pending", based_on: null });

  it("goes by based_on when the row is held", () => {
    expect(isReplan([first, second], 2)).toBe(true);
    expect(isReplan([planVersion("o1", 1, [], { status: "rejected" }), retry], 2)).toBe(false);
  });

  it("goes by an approved plan when the row is not held yet, and by the version without any plan rows", () => {
    expect(isReplan([first], 2)).toBe(true);
    expect(isReplan([], 1)).toBe(false);
    expect(isReplan(undefined, 2)).toBe(true);
  });

  it("puts the answer on the plan key", () => {
    const keys = needsKeys({ ...none, plan_version: 2 }, [first, second]);
    expect(keys[0]).toMatchObject({ kind: "plan", replan: true });
  });
});
