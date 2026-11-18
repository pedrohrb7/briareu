import { describe, expect, it } from "vitest";

import { appInfo } from "../test/fixtures";
import { DEFAULT_LIMITS } from "./validation";
import {
  defaultLeader,
  effectiveSources,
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

    expect(toNewOrchestration(form, true, appInfo())).toEqual({
      goal: "do it",
      repo_path: "/repo",
      tasks: [{ title: "one", brief: "the brief" }],
      concurrency: null,
      model: null,
      allowed_commands: ["npm test"],
      bypass_permissions: true,
      allow_git_remotes: true,
      confirm_dirty: true,
      workers_config: "isolated",
    });
  });

  it("keeps git remotes off unless the user turns them on (rule 2c)", () => {
    expect(start().allowGitRemotes).toBe(false);
    expect(toNewOrchestration(start(), false, appInfo()).allow_git_remotes).toBe(false);
    expect(toNewLeaderOrchestration(start(), { provider: "claude_code" }, false, appInfo()).allow_git_remotes).toBe(false);
    const on = run(start(), { type: "git_remotes", value: true });
    expect(toNewOrchestration(on, false, appInfo()).allow_git_remotes).toBe(true);
    expect(toNewLeaderOrchestration(on, { provider: "claude_code" }, false, appInfo()).allow_git_remotes).toBe(true);
    expect(toNewOrchestration(run(on, { type: "git_remotes", value: false }), false, appInfo()).allow_git_remotes).toBe(false);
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
    expect(toNewOrchestration(form, false, appInfo()).goal).toBe("n");
    expect(toNewLeaderOrchestration(form, { provider: "claude_code" }, false, appInfo()).goal).toBe("g");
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
    expect(toNewLeaderOrchestration(form, { provider: "claude_code", model: " opus " }, true, appInfo())).toEqual({
      goal: "goal",
      repo_path: "/repo",
      leader: { provider: "claude_code", model: "opus" },
      concurrency: 3,
      allowed_commands: ["npm test"],
      bypass_permissions: true,
      allow_git_remotes: true,
      confirm_dirty: true,
      leader_config: "isolated",
      workers_config: "isolated",
    });
    expect(toNewLeaderOrchestration(form, { provider: "claude_code", model: "  " }, false, appInfo()).leader.model).toBeNull();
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

describe("the agent configuration", () => {
  const claude = { provider: "claude_code" };
  const defaults = { leader: "mine", workers: "isolated" } as const;

  it("starts Isolated and takes the defaults once, when the app info lands", () => {
    expect(start().config).toEqual({ leader: "isolated", workers: "isolated", separate: false });
    const seeded = run(start(), { type: "agent_defaults", defaults });
    expect(seeded.config).toEqual({ leader: "mine", workers: "isolated", separate: true });
    expect(initialForm(DEFAULT_LIMITS, { leader: "mine", workers: "mine" }).config).toEqual({
      leader: "mine",
      workers: "mine",
      separate: false,
    });
    // Later defaults never overwrite what the form holds.
    expect(run(seeded, { type: "agent_defaults", defaults: { leader: "isolated", workers: "mine" } }).config).toEqual(
      seeded.config,
    );
  });

  it("keeps what the user picked before the defaults arrived", () => {
    const form = run(start(), { type: "config_source", role: "both", value: "mine" }, { type: "agent_defaults", defaults });
    expect(form.config).toEqual({ leader: "mine", workers: "mine", separate: false });
  });

  it("sets both roles with one value until split, then each apart", () => {
    const joined = run(start(), { type: "config_source", role: "both", value: "mine" });
    expect(joined.config).toEqual({ leader: "mine", workers: "mine", separate: false });
    const split = run(joined, { type: "config_split" }, { type: "config_source", role: "workers", value: "isolated" });
    expect(split.config).toEqual({ leader: "mine", workers: "isolated", separate: true });
    expect(run(split, { type: "config_source", role: "leader", value: "isolated" }).config.leader).toBe("isolated");
  });

  it("joins with the leader's value", () => {
    const split = run(start(), { type: "config_split" }, { type: "config_source", role: "leader", value: "mine" });
    expect(split.config).toEqual({ leader: "mine", workers: "isolated", separate: true });
    expect(run(split, { type: "config_join" }).config).toEqual({ leader: "mine", workers: "mine", separate: false });
  });

  it("carries both fields in the leader input and only the workers' in the manual one", () => {
    const form = run(
      start(),
      { type: "config_split" },
      { type: "config_source", role: "leader", value: "mine" },
      { type: "config_source", role: "workers", value: "isolated" },
    );
    const leaderInput = toNewLeaderOrchestration(form, claude, false, appInfo());
    expect(leaderInput.leader_config).toBe("mine");
    expect(leaderInput.workers_config).toBe("isolated");
    const manual = run(start(), { type: "config_source", role: "both", value: "mine" }, { type: "mode", value: "manual" });
    const manualInput = toNewOrchestration(manual, false, appInfo());
    expect(manualInput.workers_config).toBe("mine");
    expect("leader_config" in manualInput).toBe(false);
  });

  it("uses only the workers' value in manual mode, whatever the leader's", () => {
    const form = run(
      start(),
      { type: "config_split" },
      { type: "config_source", role: "leader", value: "mine" },
      { type: "mode", value: "manual" },
    );
    expect(effectiveSources(form, appInfo(), "claude_code")).toEqual({
      leader: null,
      workers: { source: "isolated", forcedIsolated: false },
    });
  });

  it("forces Isolated, with the reason, for a role whose CLI cannot load Mine", () => {
    const form = run(start(), { type: "config_source", role: "both", value: "mine" });
    expect(effectiveSources(form, appInfo(), "codex")).toEqual({
      leader: { source: "isolated", forcedIsolated: true },
      workers: { source: "mine", forcedIsolated: false },
    });
    expect(toNewLeaderOrchestration(form, { provider: "codex" }, false, appInfo())).toMatchObject({
      leader_config: "isolated",
      workers_config: "mine",
    });
    const noWorkerSupport = appInfo({ user_config: [{ provider: "claude_code", supported: false }] });
    expect(toNewOrchestration(run(form, { type: "mode", value: "manual" }), false, noWorkerSupport).workers_config).toBe(
      "isolated",
    );
  });

  it("sends nothing as Mine while the app info is unknown", () => {
    const form = run(start(), { type: "config_source", role: "both", value: "mine" });
    expect(effectiveSources(form, null, "claude_code")).toEqual({
      leader: { source: "isolated", forcedIsolated: false },
      workers: { source: "isolated", forcedIsolated: false },
    });
  });
});
