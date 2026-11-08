// The state of the "New orchestration" form (spec 9.3: local to the page, a reducer) and the
// pure functions around it: building the request, and wording the field errors for people.
// Validation itself is `validation.ts`; the core validates again and has the last word.

import type { ApiError } from "../bindings/ApiError";
import type { FieldError } from "../bindings/FieldError";
import type { Limits } from "../bindings/Limits";
import type { NewOrchestration } from "../bindings/NewOrchestration";

export interface DraftTask {
  /** Identity of the row while the user edits and reorders; never sent. */
  key: number;
  title: string;
  brief: string;
  /** The field was left once: an empty required value is an error from then on. */
  titleTouched: boolean;
  briefTouched: boolean;
}

export interface FormState {
  goal: string;
  goalTouched: boolean;
  repoPath: string;
  repoTouched: boolean;
  tasks: readonly DraftTask[];
  nextKey: number;
  /** Text of the number input; empty means the limits' default. */
  concurrency: string;
  model: string;
  allowedCommands: readonly string[];
  bypassPermissions: boolean;
  /** Field errors the core returned for the last submit, by field path. Cleared as fields change. */
  serverErrors: ReadonlyMap<string, string>;
  /** A repository refusal the core returned for the last submit. */
  repoRefusal: ApiError | null;
}

export type FormAction =
  | { type: "goal"; value: string }
  | { type: "goal_left" }
  | { type: "repo"; value: string }
  | { type: "repo_left" }
  | { type: "task_added" }
  | { type: "task_edited"; key: number; field: "title" | "brief"; value: string }
  | { type: "task_left"; key: number; field: "title" | "brief" }
  | { type: "task_moved"; key: number; offset: -1 | 1 }
  | { type: "task_removed"; key: number }
  | { type: "concurrency"; value: string }
  | { type: "model"; value: string }
  | { type: "command_added"; value: string }
  | { type: "command_removed"; index: number }
  | { type: "bypass"; value: boolean }
  | { type: "server_rejected"; fields: readonly FieldError[]; repoRefusal: ApiError | null };

function newTask(key: number): DraftTask {
  return { key, title: "", brief: "", titleTouched: false, briefTouched: false };
}

export function initialForm(limits: Limits): FormState {
  return {
    goal: "",
    goalTouched: false,
    repoPath: "",
    repoTouched: false,
    tasks: [newTask(1)],
    nextKey: 2,
    concurrency: String(limits.concurrency.default),
    model: "",
    allowedCommands: [],
    bypassPermissions: false,
    serverErrors: new Map(),
    repoRefusal: null,
  };
}

/** Drops the core's errors for fields whose path starts with one of `prefixes`. */
function without(errors: ReadonlyMap<string, string>, ...prefixes: string[]): ReadonlyMap<string, string> {
  if (errors.size === 0) {
    return errors;
  }
  return new Map([...errors].filter(([field]) => !prefixes.some((prefix) => field.startsWith(prefix))));
}

export function formReducer(state: FormState, action: FormAction): FormState {
  switch (action.type) {
    case "goal":
      return { ...state, goal: action.value, serverErrors: without(state.serverErrors, "goal") };
    case "goal_left":
      return { ...state, goalTouched: true };
    case "repo":
      return {
        ...state,
        repoPath: action.value,
        repoRefusal: null,
        serverErrors: without(state.serverErrors, "repo_path"),
      };
    case "repo_left":
      return { ...state, repoTouched: true };
    case "task_added":
      return {
        ...state,
        tasks: [...state.tasks, newTask(state.nextKey)],
        nextKey: state.nextKey + 1,
        serverErrors: without(state.serverErrors, "tasks"),
      };
    case "task_edited": {
      const index = state.tasks.findIndex((task) => task.key === action.key);
      return {
        ...state,
        tasks: state.tasks.map((task) =>
          task.key === action.key ? { ...task, [action.field]: action.value } : task,
        ),
        serverErrors: without(state.serverErrors, `tasks[${String(index)}].${action.field}`),
      };
    }
    case "task_left":
      return {
        ...state,
        tasks: state.tasks.map((task) =>
          task.key === action.key ? { ...task, [`${action.field}Touched`]: true } : task,
        ),
      };
    case "task_moved": {
      const from = state.tasks.findIndex((task) => task.key === action.key);
      const to = from + action.offset;
      const moving = state.tasks[from];
      const other = state.tasks[to];
      if (moving === undefined || other === undefined) {
        return state;
      }
      const tasks = [...state.tasks];
      tasks[from] = other;
      tasks[to] = moving;
      return { ...state, tasks, serverErrors: without(state.serverErrors, "tasks") };
    }
    case "task_removed":
      return {
        ...state,
        tasks: state.tasks.filter((task) => task.key !== action.key),
        serverErrors: without(state.serverErrors, "tasks"),
      };
    case "concurrency":
      return { ...state, concurrency: action.value, serverErrors: without(state.serverErrors, "concurrency") };
    case "model":
      return { ...state, model: action.value, serverErrors: without(state.serverErrors, "model") };
    case "command_added":
      return {
        ...state,
        allowedCommands: [...state.allowedCommands, action.value],
        serverErrors: without(state.serverErrors, "allowed_commands"),
      };
    case "command_removed":
      return {
        ...state,
        allowedCommands: state.allowedCommands.filter((_, index) => index !== action.index),
        serverErrors: without(state.serverErrors, "allowed_commands"),
      };
    case "bypass":
      return { ...state, bypassPermissions: action.value };
    case "server_rejected":
      return {
        ...state,
        serverErrors: new Map(action.fields.map((error) => [error.field, error.message])),
        repoRefusal: action.repoRefusal,
      };
  }
}

/** The request for the core. Text is trimmed where the core compares trimmed (rule 5). */
export function toNewOrchestration(state: FormState, confirmDirty: boolean): NewOrchestration {
  const concurrency = state.concurrency.trim();
  const model = state.model.trim();
  return {
    goal: state.goal.trim(),
    repo_path: state.repoPath.trim(),
    tasks: state.tasks.map((task) => ({ title: task.title.trim(), brief: task.brief })),
    concurrency: concurrency === "" ? null : Number(concurrency),
    model: model === "" ? null : model,
    allowed_commands: state.allowedCommands.map((command) => command.trim()),
    bypass_permissions: state.bypassPermissions,
    confirm_dirty: confirmDirty,
  };
}

/** The field path of subtask `index`'s `field`, as validation and the core name it. */
export const taskField = (index: number, field: "title" | "brief"): string =>
  `tasks[${String(index)}].${field}`;
