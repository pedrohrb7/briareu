import { describe, expect, it } from "vitest";

import { applyView, check, leaderMessage, planVersion, question, reviewSummary } from "../../test/fixtures";
import { resultTimeline, type TimelineInput } from "./resultTimeline";

const none: TimelineInput = { plans: [], questions: [], leaderMessages: [], checks: [], summaries: [], applies: [] };

const texts = (input: Partial<TimelineInput>): string[] => resultTimeline({ ...none, ...input }).map((line) => line.text);

describe("what happened", () => {
  it("tells the plans: proposed by the leader, edited, approved with what changed, or sent back", () => {
    const diff = { added: [{ ref: "s5", title: "README" }], removed: [], changed: [{ ref: "s3", title: "Button", fields: ["brief" as const] }], rerun: [] };
    expect(
      texts({
        plans: [
          planVersion("o1", 1, [], { status: "edited", created_at: 10 }),
          planVersion("o1", 2, [], { author: "user", edits_version: 1, status: "approved", created_at: 20, decided_at: 20 }),
          planVersion("o1", 3, [], { based_on: 2, diff, status: "rejected", created_at: 30, decided_at: 31 }),
          planVersion("o1", 4, [], { based_on: 2, diff, status: "approved", created_at: 40, decided_at: 41 }),
        ],
      }),
    ).toEqual([
      "Leader proposed plan v1",
      "You edited and approved v2",
      "Leader proposed a change, v3",
      "You sent feedback on v3",
      "Leader proposed a change, v4",
      "You approved v4: s3 changed, 1 added",
    ]);
  });

  it("names the subtask whose forwarded question the user answered, and skips the leader's own answers", () => {
    const worker = question("o1", "q1", {
      addressed_to: "leader",
      asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Button" },
      state: "answered",
      answered_by: "leader",
      answered_at: 50,
    });
    expect(
      texts({
        questions: [
          worker,
          question("o1", "q2", { forwards_question_id: worker.id, state: "answered", answered_by: "user", answered_at: 40 }),
          question("o1", "q3", { state: "answered", answered_by: "user", answered_at: 60 }),
        ],
      }),
    ).toEqual(["You answered s3", "You answered the leader"]);
  });

  it("tells messages, checks, summaries, the decisions and the applies, oldest first", () => {
    expect(
      texts({
        leaderMessages: [leaderMessage("o1", 1, { created_at: 15 })],
        checks: [
          check("o1", "c1", {
            state: "finished",
            ended_at: 20,
            results: [
              { command: "npm test", exit_code: 0, signal: null, duration_ms: 1, timed_out: false, output: "", output_truncated: false, output_seq: null },
              { command: "npm run lint", exit_code: 0, signal: null, duration_ms: 1, timed_out: false, output: "", output_truncated: false, output_seq: null },
            ],
          }),
          check("o1", "c2", {
            state: "finished",
            ended_at: 25,
            results: [{ command: "npm test", exit_code: 1, signal: null, duration_ms: 1, timed_out: false, output: "", output_truncated: false, output_seq: null }],
          }),
          check("o1", "c3", { state: "running" }),
        ],
        summaries: [
          reviewSummary("o1", "r1", 1, { created_at: 30, state: "changes_requested", decided_at: 31 }),
          reviewSummary("o1", "r2", 2, { created_at: 40, state: "approved", decided_at: 41 }),
        ],
        applies: [
          applyView("a1", "o1", {
            applied_at: 50,
            undone_at: 60,
            state: "undone",
            subtasks: [
              { task_id: "t2", ref: "s2", title: "CSV formatter", accept_commit: "a" },
              { task_id: "t3", ref: "s3", title: "Button", accept_commit: "b" },
            ],
          }),
        ],
      }),
    ).toEqual([
      "You messaged the leader",
      "Checks passed: npm test, npm run lint",
      "Check failed: npm test",
      "Leader sent the summary",
      "You asked for changes",
      "Leader sent the summary, round 2",
      "You approved the result",
      "You applied s2 and s3 to your folder",
      "You undid the apply of s2 and s3",
    ]);
  });
});
