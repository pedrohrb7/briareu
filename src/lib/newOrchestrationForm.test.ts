import { describe, expect, it } from "vitest";

import { DEFAULT_LIMITS } from "./validation";
import {
  formReducer,
  initialForm,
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
      { type: "goal", value: "  do it  " },
      { type: "repo", value: " /repo " },
      { type: "task_edited", key: 1, field: "title", value: " one " },
      { type: "task_edited", key: 1, field: "brief", value: "the brief" },
      { type: "concurrency", value: "" },
      { type: "model", value: "  " },
      { type: "command_added", value: " npm test " },
      { type: "bypass", value: true },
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
      confirm_dirty: true,
    });
  });
});
