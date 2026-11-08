import { describe, expect, it } from "vitest";

import { hasProblems } from "./orchestrationState";

const none = { queued: 0, starting: 0, running: 0, waiting: 0, succeeded: 0, failed: 0, cancelled: 0, interrupted: 0 };

describe("hasProblems", () => {
  it("is false when every worker succeeded, runs or waits", () => {
    expect(hasProblems({ worker_counts: { ...none, succeeded: 2, running: 1, queued: 1 } })).toBe(false);
  });

  it("is true for a failed, cancelled or interrupted worker", () => {
    expect(hasProblems({ worker_counts: { ...none, failed: 1 } })).toBe(true);
    expect(hasProblems({ worker_counts: { ...none, cancelled: 1 } })).toBe(true);
    expect(hasProblems({ worker_counts: { ...none, interrupted: 1 } })).toBe(true);
  });
});
