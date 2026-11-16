import { describe, expect, it } from "vitest";

import { DEFAULT_LIMITS } from "./validation";
import {
  defaultLeader,
  formReducer,
  initialForm,
  leaderModelShown,
  toNewLeaderOrchestration,
  toNewOrchestration,
  type FormAction,
  type FormState,
} from "./newOrchestrationForm";

const run = (state: FormState, ...actions: FormAction[]): FormState => actions.reduce(formReducer, state);
const start = (): FormState => initialForm(DEFAULT_LIMITS);

describe("formReducer", () => {
  it("starts with one empty subtask and the default concurrency", () => {
    const form = start();
    expect(form.tasks).toHaveLength(1);
    expect(form.concurrency).toBe("4");
  });

  it("swaps a subtask with its neighbour and ignores moves past the ends", () => {
    let form = run(start(), { type: "task_added" }, { type: "task_added" });
    form = run(
      form,
      { type: "task_edited", key: 1, field: "title", value: "a" },
      { type: "task_edited", key: 2, field: "title", value: "b" },
      { type: "task_edited", key: 3, field: "title", value: "c" },
    );

    form = run(form, { type: "task_moved", key: 3, offset: -1 });
    expect(form.tasks.map((task) => task.title)).toEqual(["a", "c", "b"]);

    expect(run(form, { type: "task_moved", key: 1, offset: -1 })).toBe(form);
    expect(run(form, { type: "task_moved", key: 2, offset: 1 })).toBe(form);
  });

  it("gives every subtask a key that never repeats, even after removals", () => {
    const form = run(start(), { type: "task_added" }, { type: "task_removed", key: 2 }, { type: "task_added" });
    expect(form.tasks.map((task) => task.key)).toEqual([1, 3]);
  });

  it("clears the core's error of a field when that field changes, and only that one", () => {
    const form = run(start(), {
      type: "server_rejected",
      fields: [
        { field: "goal", message: "must not be empty" },
        { field: "tasks[0].title", message: "must not be empty" },
      ],
      repoRefusal: null,
    });
    expect(form.serverErrors.size).toBe(2);

    const edited = run(form, { type: "goal", value: "x" });
    expect([...edited.serverErrors.keys()]).toEqual(["tasks[0].title"]);
  });
});

describe("toNewOrchestration", () => {
  it("trims, sends null for the defaults and carries the flags", () => {
    let form = run(
      start(),
      { type: "name", value: "  do it  " },
      { type: "repo", value: " /repo " },
      { type: "task_edited", key: 1, field: "title", value: " one " },
      { type: "task_edited", key: 1, field: "brief", value: "the brief" },
      { type: "concurrency", value: "" },
      { type: "model", value: "  " },
      { type: "command_added", value: " npm test " },
      { type: "bypass", value: true },
      { type: "git_remotes", value: true },
    );
    form = run(form);

    expect(toNewOrchestration(form, true)).toEqual({
      goal: "do it",
      repo_path: "/repo",
      tasks: [{ title: "one", brief: "the brief" }],
      concurrency: null,
      model: null,
      allowed_commands: ["npm test"],
      bypass_permissions: true,
      allow_git_remotes: true,
      confirm_dirty: true,
    });
  });

  it("keeps git remotes off unless the user turns them on (rule 2c)", () => {
    expect(start().allowGitRemotes).toBe(false);
    expect(toNewOrchestration(start(), false).allow_git_remotes).toBe(false);
    expect(toNewLeaderOrchestration(start(), { provider: "claude_code" }, false).allow_git_remotes).toBe(false);
    const on = run(start(), { type: "git_remotes", value: true });
    expect(toNewOrchestration(on, false).allow_git_remotes).toBe(true);
    expect(toNewLeaderOrchestration(on, { provider: "claude_code" }, false).allow_git_remotes).toBe(true);
    expect(toNewOrchestration(run(on, { type: "git_remotes", value: false }), false).allow_git_remotes).toBe(false);
  });
});

describe("the leader form", () => {
  const claude = { provider: "claude_code", label: "Claude Code", installed: true, supports_tools: true };
  const codex = { provider: "codex", label: "Codex", installed: false, supports_tools: false };

  it("starts with a leader and clears the core's errors when the mode changes", () => {
    expect(start().mode).toBe("leader");
    const form = run(
      start(),
      { type: "server_rejected", fields: [{ field: "goal", message: "m" }], repoRefusal: null },
      { type: "mode", value: "manual" },
    );
    expect(form.mode).toBe("manual");
    expect(form.serverErrors.size).toBe(0);
  });

  it("keeps the goal of the leader form and the name of the manual form apart", () => {
    const form = run(start(), { type: "goal", value: "g" }, { type: "name", value: "n" });
    expect(toNewOrchestration(form, false).goal).toBe("n");
    expect(toNewLeaderOrchestration(form, { provider: "claude_code" }, false).goal).toBe("g");
  });

  it("builds the request: trimmed, no subtasks, the leader's model apart", () => {
    const form = run(
      start(),
      { type: "goal", value: " goal " },
      { type: "repo", value: " /repo " },
      { type: "concurrency", value: " 3 " },
      { type: "command_added", value: " npm test " },
      { type: "bypass", value: true },
      { type: "git_remotes", value: true },
    );
    expect(toNewLeaderOrchestration(form, { provider: "claude_code", model: " opus " }, true)).toEqual({
      goal: "goal",
      repo_path: "/repo",
      leader: { provider: "claude_code", model: "opus" },
      concurrency: 3,
      allowed_commands: ["npm test"],
      bypass_permissions: true,
      allow_git_remotes: true,
      confirm_dirty: true,
    });
    expect(toNewLeaderOrchestration(form, { provider: "claude_code", model: "  " }, false).leader.model).toBeNull();
  });

  it("picks the previous leader if it can still lead, else the first that can, else the first listed", () => {
    expect(defaultLeader([codex, claude], { provider: "claude_code", model: null })).toBe("claude_code");
    expect(defaultLeader([codex, claude], { provider: "codex", model: null })).toBe("claude_code");
    expect(defaultLeader([codex, claude], null)).toBe("claude_code");
    expect(defaultLeader([codex], null)).toBe("codex");
    expect(defaultLeader([], null)).toBe("");
  });

  it("prefills the model only for the previous leader, and never over what the user typed", () => {
    const last = { provider: "claude_code", model: "opus" };
    expect(leaderModelShown(start(), "claude_code", last)).toBe("opus");
    expect(leaderModelShown(start(), "codex", last)).toBe("");
    expect(leaderModelShown(start(), "claude_code", { provider: "claude_code" })).toBe("");
    const typed = run(start(), { type: "leader_model", value: "" });
    expect(leaderModelShown(typed, "claude_code", last)).toBe("");
  });
});
