import { describe, expect, it } from "vitest";

import { summary } from "../../test/fixtures";
import { orchestrationStatus } from "./status";

const leader = { mode: "leader", stage: "running" } as const;
const needs = (overrides: Partial<ReturnType<typeof summary>["needs_user"]>) => ({
  plan_version: null,
  questions: [],
  review: null,
  leader_action: null,
  notices: 0,
  ...overrides,
});

describe("orchestrationStatus", () => {
  it("says a manual orchestration is running, or finished (green, or warning when workers had problems)", () => {
    expect(orchestrationStatus(summary("o"))).toMatchObject({ words: "Running", dot: "running", needs: 0 });
    expect(orchestrationStatus(summary("o", { state: "finished" }))).toMatchObject({ words: "Finished", dot: "success" });
    const problems = { queued: 0, starting: 0, running: 0, waiting: 0, succeeded: 1, failed: 1, cancelled: 0, interrupted: 0 };
    expect(orchestrationStatus(summary("o", { state: "finished", worker_counts: problems })).dot).toBe("warning");
  });

  it("says the stage of a leader orchestration", () => {
    const words = (stage: NonNullable<ReturnType<typeof summary>["stage"]>) => orchestrationStatus(summary("o", { ...leader, stage })).words;
    expect(words("planning")).toBe("Planning");
    expect(words("awaiting_approval")).toBe("Plan to approve");
    expect(words("running")).toBe("Running");
    expect(words("reviewing")).toBe("Checking the result");
    expect(words("awaiting_review")).toBe("Result to review");
    expect(words("completed")).toBe("Completed");
    expect(words("cancelled")).toBe("Cancelled");
    expect(words("leader_stopped")).toBe("Leader stopped");
    expect(words("interrupted")).toBe("Interrupted");
  });

  it("counts what waits for the user and turns the sidebar dot to the accent", () => {
    const status = orchestrationStatus(summary("o", { ...leader, needs_user: needs({ plan_version: 1, questions: ["q1", "q2"] }) }));
    expect(status.needs).toBe(3);
    expect(status.sideDot).toBe("accent");
  });

  it("says a question is waiting on Home, with a ring, and merged once merged", () => {
    const asking = orchestrationStatus(summary("o", { ...leader, needs_user: needs({ questions: ["q1"] }) }));
    expect(asking.listWords).toBe("question waiting");
    expect(asking.listDot).toBe("waiting");
    const merged = orchestrationStatus(summary("o", { ...leader, stage: "completed", merge: { commit: "abc", at: 1 } }));
    expect(merged.listWords).toBe("merged");
  });

  it("says a completed orchestration is not merged until it is, unless it started detached", () => {
    expect(orchestrationStatus(summary("o", { ...leader, stage: "completed", base_ref: "main", merge: null })).notMerged).toBe(true);
    expect(orchestrationStatus(summary("o", { ...leader, stage: "completed", base_ref: "main", merge: { commit: "abc", at: 1 } })).notMerged).toBe(false);
    expect(orchestrationStatus(summary("o", { ...leader, stage: "completed", base_ref: null, merge: null })).notMerged).toBe(false);
    expect(orchestrationStatus(summary("o", { ...leader, stage: "running", base_ref: "main" })).notMerged).toBe(false);
  });

  it("shows the warning dot while the repository is missing", () => {
    expect(orchestrationStatus(summary("o", { repo_missing: true })).sideDot).toBe("warning");
  });
});
