import { describe, expect, it } from "vitest";

import type { NeedsUser } from "../bindings/NeedsUser";
import { notice, planVersion } from "../test/fixtures";
import { isReplan, newNeedsItems, needsKeys } from "./needsYou";

const none: NeedsUser = { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 };

describe("needsKeys", () => {
  it("orders leader, plan, questions oldest first, summary", () => {
    const keys = needsKeys({ plan_version: 2, questions: ["q1", "q3"], review: "sum1", leader_action: "resume", notices: 0 });
    expect(keys.map((k) => k.key)).toEqual(["leader:resume", "plan:2", "question:q1", "question:q3", "summary:sum1"]);
  });

  it("is empty when nothing waits", () => {
    expect(needsKeys(none)).toEqual([]);
  });

  it("puts the notices last, with the rows held, oldest first", () => {
    const rows = [
      notice("n1", "o1"),
      notice("n2", "o1", { kind: "repository_changed", dismissed_at: 9 }),
      notice("n3", "o1", { kind: "repository_unchecked" }),
    ];
    const keys = needsKeys({ ...none, review: "sum1", notices: 2 }, undefined, rows);
    expect(keys.map((k) => k.key)).toEqual(["summary:sum1", "notice:n1", "notice:n3"]);
    expect(keys[1]).toMatchObject({ kind: "notice", noticeId: "n1", noticeKind: "conflict_markers" });
    expect(keys[2]).toMatchObject({ noticeKind: "repository_unchecked" });
  });

  it("counts every kind of notice, also when nothing else waits (a finished orchestration)", () => {
    const kinds = ["conflict_markers", "git_remote_command", "repository_changed", "repository_unchecked"] as const;
    const rows = kinds.map((kind, index) => notice(`n${String(index)}`, "o1", { kind }));
    expect(needsKeys({ ...none, notices: 4 }, undefined, rows).map((k) => (k.kind === "notice" ? k.noticeKind : null))).toEqual(kinds);
  });

  it("numbers the notices by position while the rows are not held, and trusts the count", () => {
    expect(needsKeys({ ...none, notices: 2 }).map((k) => k.key)).toEqual(["notice:unread:1", "notice:unread:2"]);
    expect(needsKeys({ ...none, notices: 2 }, undefined, [notice("n1", "o1")]).map((k) => k.key)).toEqual([
      "notice:n1",
      "notice:unread:2",
    ]);
    // A dismissal the summary has not reached yet: the count still says one.
    expect(needsKeys({ ...none, notices: 1 }, undefined, [notice("n1", "o1"), notice("n2", "o1")]).map((k) => k.key)).toEqual(["notice:n1"]);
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

  it("reports the notices beyond the previous count as new, and a dismissal as nothing", () => {
    const rows = [notice("n1", "o1"), notice("n2", "o1"), notice("n3", "o1")];
    const one: NeedsUser = { ...none, notices: 1 };
    expect(newNeedsItems(one, { ...none, notices: 3 }, undefined, rows).map((k) => k.key)).toEqual(["notice:n2", "notice:n3"]);
    expect(newNeedsItems({ ...none, notices: 3 }, one, undefined, rows)).toEqual([]);
    expect(newNeedsItems(one, one, undefined, rows)).toEqual([]);
  });

  it("tells the new notices by id when the rows were held before and now", () => {
    const before = [notice("n1", "o1"), notice("n2", "o1")];
    const after = [notice("n1", "o1"), notice("n3", "o1")];
    const two: NeedsUser = { ...none, notices: 2 };
    // One was dismissed and one arrived: the count does not move, the ids do.
    expect(newNeedsItems(two, two, undefined, after, before).map((k) => k.key)).toEqual(["notice:n3"]);
    // A dismissal alone notifies nothing.
    expect(newNeedsItems(two, { ...none, notices: 1 }, undefined, [notice("n1", "o1")], before)).toEqual([]);
    // Without the earlier rows the count decides, as before.
    expect(newNeedsItems(two, two, undefined, after)).toEqual([]);
  });

  it("does not take a notice for the plan or question that came with it", () => {
    const rows = [notice("n1", "o1")];
    const items = newNeedsItems(none, { ...none, plan_version: 1, notices: 1 }, undefined, rows);
    expect(items.map((k) => k.key)).toEqual(["plan:1", "notice:n1"]);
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
