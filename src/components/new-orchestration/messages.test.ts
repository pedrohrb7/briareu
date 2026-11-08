import { describe, expect, it } from "vitest";

import { describeError, describeRefusal } from "./messages";

describe("wording", () => {
  it("puts the field in front of the core's message and numbers subtasks from 1", () => {
    expect(describeError("goal", "must not be empty")).toBe("Goal must not be empty");
    expect(describeError("goal", "must not be empty", "manual")).toBe("Name must not be empty");
    expect(describeError("concurrency", "must be between 1 and 8")).toBe("Parallel must be between 1 and 8");
    expect(describeError("leader.model", "contains a control character")).toBe("Model contains a control character");
    expect(describeError("tasks[1].title", "is the same as the title of tasks[0]; titles must be unique")).toBe(
      "Title is the same as the title of subtask 1; titles must be unique",
    );
    expect(describeError("tasks", "needs at least one task")).toBe("Add at least one subtask.");
    expect(describeError("allowed_commands[0]", "is listed more than once")).toBe("Command is listed more than once");
  });

  it("explains each repository refusal", () => {
    const error = { fields: [], details: null, message: "m" };
    expect(describeRefusal({ ...error, code: "repo_not_found" })).toMatch(/does not exist/);
    expect(describeRefusal({ ...error, code: "repo_not_git" })).toMatch(/not a git repository/);
    expect(describeRefusal({ ...error, code: "repo_bare" })).toMatch(/bare/);
    expect(describeRefusal({ ...error, code: "repo_no_commits" })).toMatch(/no commits/);
    expect(describeRefusal({ ...error, code: "internal", message: "disk full" })).toMatch(/disk full/);
  });
});
