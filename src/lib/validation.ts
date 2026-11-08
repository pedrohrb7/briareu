// Client-side mirror of spec 5.4 for instant form feedback. The core stays authoritative: it
// validates again, and its field errors use the same paths (`tasks[2].title`). Messages match
// crates/orquestra-core/src/orchestrator/validate.rs.

import type { FieldError } from "../bindings/FieldError";
import type { Limits } from "../bindings/Limits";
import type { NewLeaderOrchestration } from "../bindings/NewLeaderOrchestration";
import type { NewOrchestration } from "../bindings/NewOrchestration";
import type { PlanInput } from "../bindings/PlanInput";
import type { PlanSubtaskView } from "../bindings/PlanSubtaskView";
import type { PlanVersionView } from "../bindings/PlanVersionView";
import type { SubtaskView } from "../bindings/SubtaskView";

/** Used until `app_info` has answered; the values of spec 5.2. */
export const DEFAULT_LIMITS: Limits = {
  concurrency: { min: 1, max: 8, default: 4 },
  title_max: 120,
  brief_max: 100_000,
  goal_max: 4000,
  tasks_max: 50,
  allowed_commands_max: 50,
  allowed_command_max: 200,
  message_max: 20_000,
  feedback_max: 20_000,
  answer_max: 20_000,
  key_max: 40,
  model_max: 200,
  rationale_max: 10_000,
};

// Same as Rust's char::is_control: Cc (C0, DEL, C1).
// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/u;

/** Characters as the core counts them (code points, not UTF-16 units). */
const length = (text: string): number => Array.from(text).length;

/** The checks of the goal and the repository, which both forms ask first. */
function checkIdentity(
  input: { goal: string; repo_path: string },
  limits: Limits,
  add: Add,
): void {
  if (input.goal.trim() === "") {
    add("goal", "must not be empty");
  } else if (length(input.goal) > limits.goal_max) {
    add("goal", `must be at most ${String(limits.goal_max)} characters`);
  }
  if (input.repo_path.trim() === "") {
    add("repo_path", "must not be empty");
  }
}

/** The checks of the settings both forms share: parallel limit, model, allowlist. */
function checkSettings(
  input: {
    concurrency?: number | null | undefined;
    model?: string | null | undefined;
    allowed_commands: readonly string[];
  },
  limits: Limits,
  add: Add,
): void {
  const { concurrency } = input;
  if (concurrency != null) {
    const { min, max } = limits.concurrency;
    if (!Number.isInteger(concurrency) || concurrency < min || concurrency > max) {
      add("concurrency", `must be between ${String(min)} and ${String(max)}`);
    }
  }

  if (input.model != null && input.model.trim() === "") {
    add("model", "must not be empty when set");
  }

  const commands = input.allowed_commands;
  if (commands.length > limits.allowed_commands_max) {
    add(
      "allowed_commands",
      `has ${String(commands.length)} entries, at most ${String(limits.allowed_commands_max)} are allowed`,
    );
  }
  const accepted = new Set<string>();
  commands.forEach((command, index) => {
    const field = `allowed_commands[${String(index)}]`;
    const trimmed = command.trim();
    if (length(command) > limits.allowed_command_max) {
      add(field, `must be at most ${String(limits.allowed_command_max)} characters`);
    } else if (trimmed === "") {
      add(field, "is empty");
    } else if (CONTROL.test(trimmed)) {
      add(field, "contains a control character");
    } else if (/[()]/.test(trimmed)) {
      add(field, "contains a parenthesis");
    } else if (accepted.has(trimmed)) {
      add(field, "is listed more than once");
    } else {
      accepted.add(trimmed);
    }
  });
}

/** Every problem with `input`, in field order; empty when acceptable. Repository checks are the core's. */
export function validateNewOrchestration(
  input: NewOrchestration,
  limits: Limits = DEFAULT_LIMITS,
): FieldError[] {
  const errors: FieldError[] = [];
  const add: Add = (field, message) => {
    errors.push({ field, message });
  };
  checkIdentity(input, limits, add);

  if (input.tasks.length === 0) {
    add("tasks", "needs at least one task");
  } else if (input.tasks.length > limits.tasks_max) {
    add("tasks", `has ${String(input.tasks.length)} tasks, at most ${String(limits.tasks_max)} are allowed`);
  }
  const firstWithTitle = new Map<string, number>();
  input.tasks.forEach((task, index) => {
    const field = `tasks[${String(index)}].title`;
    if (task.title.trim() === "") {
      add(field, "must not be empty");
    } else if (length(task.title) > limits.title_max) {
      add(field, `must be at most ${String(limits.title_max)} characters`);
    }
    const title = task.title.trim();
    if (title !== "") {
      const first = firstWithTitle.get(title);
      if (first === undefined) {
        firstWithTitle.set(title, index);
      } else {
        add(field, `is the same as the title of tasks[${String(first)}]; titles must be unique`);
      }
    }
    const brief = `tasks[${String(index)}].brief`;
    if (task.brief.trim() === "") {
      add(brief, "must not be empty");
    } else if (length(task.brief) > limits.brief_max) {
      add(brief, `must be at most ${String(limits.brief_max)} characters`);
    }
  });
  checkSettings(input, limits, add);

  return errors;
}

/** Every problem with a leader orchestration's input (the leader's model is checked like a worker model). */
export function validateNewLeaderOrchestration(
  input: NewLeaderOrchestration,
  limits: Limits = DEFAULT_LIMITS,
): FieldError[] {
  const errors: FieldError[] = [];
  const add: Add = (field, message) => {
    errors.push({ field, message });
  };
  checkIdentity(input, limits, add);
  checkSettings(input, limits, add);
  if (input.leader.provider.trim() === "") {
    add("leader.provider", "must not be empty");
  }
  const model = input.leader.model;
  if (model != null) {
    if (model.trim() === "") {
      add("leader.model", "must not be empty when set");
    } else if (length(model) > limits.model_max) {
      add("leader.model", `must be at most ${String(limits.model_max)} characters`);
    }
  }
  return errors;
}

/** The first message per field, for showing next to inputs. */
export function errorsByField(errors: readonly FieldError[]): ReadonlyMap<string, string> {
  const byField = new Map<string, string>();
  for (const { field, message } of errors) {
    if (!byField.has(field)) {
      byField.set(field, message);
    }
  }
  return byField;
}

// --- Plans (mirror of crates/orquestra-core/src/orchestrator/leader/plan.rs, `validate`) -------

/** The provider of a subtask that names none. */
export const DEFAULT_PROVIDER = "claude_code";

/** How far a subtask of the current plan has got, as far as a replan cares. */
export type Progress = "not_ended" | "ended_unaccepted" | "accepted";

/** The approved plan a proposal changes, with the progress of each subtask by ref. */
export interface CurrentPlan {
  subtasks: readonly PlanSubtaskView[];
  progress: ReadonlyMap<string, Progress>;
}

export interface PlanContext {
  limits?: Limits;
  /** Providers that are installed; `null` while unknown (the core still checks). */
  providers: ReadonlySet<string> | null;
  /** The approved plan this one replaces; `null` for the first plan. */
  current: CurrentPlan | null;
  /** The refs a key may name: the current plan's, plus the pending proposal's when editing it. */
  knownRefs: readonly string[];
}

/** The progress of a subtask as the core derives it for a replan. */
export function progressOf(subtask: SubtaskView): Progress {
  switch (subtask.status) {
    case "accepted":
      return "accepted";
    case "succeeded":
    case "conflict":
    case "failed":
    case "cancelled":
    case "interrupted":
      return "ended_unaccepted";
    default:
      return "not_ended";
  }
}

/** The current plan (latest approved version) with progress, from what the store holds. */
export function currentPlanOf(
  plans: readonly PlanVersionView[],
  subtasks: readonly SubtaskView[],
): CurrentPlan | null {
  const approved = plans.filter((plan) => plan.status === "approved").at(-1);
  if (approved === undefined) {
    return null;
  }
  const progress = new Map<string, Progress>();
  for (const subtask of subtasks) {
    if (subtask.status !== "removed") {
      progress.set(subtask.ref, progressOf(subtask));
    }
  }
  return { subtasks: approved.subtasks, progress };
}

const isRefShaped = (text: string): boolean => /^s[0-9]+$/.test(text);

const normalizedProvider = (provider: string | null | undefined): string => {
  const trimmed = provider?.trim() ?? "";
  return trimmed === "" ? DEFAULT_PROVIDER : trimmed;
};

const normalizedModel = (model: string | null | undefined): string | null => {
  const trimmed = model?.trim() ?? "";
  return trimmed === "" ? null : trimmed;
};

/**
 * Every problem with a plan, in field order (`subtasks[2].depends_on[0]`), with the core's
 * messages. A plan with no subtask is valid here, as in the core; see `planApprovalErrors`.
 * The rationale is the leader's and is not checked: the user's edits have none.
 */
export function validatePlan(input: PlanInput, context: PlanContext): FieldError[] {
  const limits = context.limits ?? DEFAULT_LIMITS;
  const errors: FieldError[] = [];
  const add = (field: string, message: string): void => {
    errors.push({ field, message });
  };
  const text = (field: string, value: string, max: number): void => {
    if (value.trim() === "") {
      add(field, "must not be empty");
    } else if (length(value) > max) {
      add(field, `must be at most ${String(max)} characters`);
    }
  };

  if (input.subtasks.length > limits.tasks_max) {
    add(
      "subtasks",
      `has ${String(input.subtasks.length)} subtasks, at most ${String(limits.tasks_max)} are allowed`,
    );
  }

  // Pass 1: the keys, because dependencies point at them.
  const known = new Set(context.knownRefs);
  const firstWithKey = new Map<string, number>();
  input.subtasks.forEach((subtask, index) => {
    const field = `subtasks[${String(index)}].key`;
    const key = subtask.key.trim();
    if (key === "") {
      add(field, "must not be empty");
      return;
    }
    if (length(key) > limits.key_max) {
      add(field, `must be at most ${String(limits.key_max)} characters`);
    }
    const first = firstWithKey.get(key);
    if (first !== undefined) {
      add(field, `is the same as the key of subtasks[${String(first)}]; keys must be unique`);
      return;
    }
    firstWithKey.set(key, index);
    if (isRefShaped(key) && !known.has(key)) {
      add(
        field,
        `\`${key}\` looks like a subtask ref but names no subtask of the plan; use a different key for a new subtask`,
      );
    }
  });

  // Pass 2: each subtask on its own.
  interface Valid {
    key: string;
    title: string;
    brief: string;
    provider: string;
    model: string | null;
    dependsOn: string[];
  }
  const firstWithTitle = new Map<string, number>();
  const valid: Valid[] = [];
  input.subtasks.forEach((subtask, index) => {
    const title = subtask.title.trim();
    const titleField = `subtasks[${String(index)}].title`;
    text(titleField, title, limits.title_max);
    if (title !== "") {
      const first = firstWithTitle.get(title);
      if (first === undefined) {
        firstWithTitle.set(title, index);
      } else {
        add(titleField, `is the same as the title of subtasks[${String(first)}]; titles must be unique`);
      }
    }
    text(`subtasks[${String(index)}].brief`, subtask.brief, limits.brief_max);

    const provider = normalizedProvider(subtask.provider);
    if (context.providers !== null && !context.providers.has(provider)) {
      add(`subtasks[${String(index)}].provider`, `unavailable provider \`${provider}\``);
    }
    const model = normalizedModel(subtask.model);
    if (model !== null && length(model) > limits.model_max) {
      add(`subtasks[${String(index)}].model`, `must be at most ${String(limits.model_max)} characters`);
    }

    const key = subtask.key.trim();
    const dependsOn: string[] = [];
    subtask.depends_on.forEach((raw, depIndex) => {
      const field = `subtasks[${String(index)}].depends_on[${String(depIndex)}]`;
      const dep = raw.trim();
      if (dep === key) {
        add(field, "a subtask cannot depend on itself");
      } else if (!firstWithKey.has(dep)) {
        add(field, `\`${dep}\` is not the key of a subtask of this plan`);
      } else if (dependsOn.includes(dep)) {
        add(field, `\`${dep}\` is listed twice`);
      } else {
        dependsOn.push(dep);
      }
    });
    valid.push({ key, title, brief: subtask.brief, provider, model, dependsOn });

    if (subtask.rerun) {
      checkRerun(add, index, key, context.current);
    }
  });

  reportCycles(add, valid);
  if (context.current !== null) {
    checkAcceptedKept(add, valid, context.current);
  }
  return errors;
}

/** A plan needs at least one subtask to be approved. */
export function planApprovalErrors(input: PlanInput): FieldError[] {
  return input.subtasks.length === 0
    ? [{ field: "subtasks", message: "a plan needs at least one subtask to be approved" }]
    : [];
}

type Add = (field: string, message: string) => void;

function checkRerun(add: Add, index: number, key: string, current: CurrentPlan | null): void {
  const field = `subtasks[${String(index)}].rerun`;
  if (current === null || !current.subtasks.some((subtask) => subtask.ref === key)) {
    add(field, "only a subtask of the current plan that ended without being accepted can run again");
    return;
  }
  switch (current.progress.get(key) ?? "not_ended") {
    case "ended_unaccepted":
      break;
    case "accepted":
      add(field, `\`${key}\` is already accepted; it cannot run again`);
      break;
    case "not_ended":
      add(field, `\`${key}\` has not ended; only an ended, unaccepted subtask can run again`);
      break;
  }
}

/** In a replan, every accepted subtask stays, unchanged; moving it in the order is allowed. */
function checkAcceptedKept(
  add: Add,
  valid: readonly { key: string; title: string; brief: string; provider: string; model: string | null; dependsOn: string[] }[],
  current: CurrentPlan,
): void {
  for (const old of current.subtasks) {
    if (current.progress.get(old.ref) !== "accepted") {
      continue;
    }
    const index = valid.findIndex((subtask) => subtask.key === old.ref);
    const next = valid[index];
    if (next === undefined) {
      add("subtasks", `the accepted subtask ${old.ref} "${old.title}" must stay in the plan, unchanged`);
      continue;
    }
    const changed = (field: string, differs: boolean): void => {
      if (differs) {
        add(`subtasks[${String(index)}].${field}`, `${old.ref} is accepted and cannot be changed`);
      }
    };
    changed("title", next.title !== old.title);
    changed("brief", next.brief !== old.brief);
    changed("provider", next.provider !== old.provider);
    changed("model", next.model !== normalizedModel(old.model));
    const oldDeps = new Set(old.depends_on);
    const newDeps = new Set(next.dependsOn);
    changed(
      "depends_on",
      oldDeps.size !== newDeps.size || [...oldDeps].some((dep) => !newDeps.has(dep)),
    );
  }
}

/**
 * Every subtask on a cycle gets an error at the first of its dependencies that leads back to
 * it; subtasks that merely depend on a cycle are not reported (Kahn's algorithm, as the core).
 */
function reportCycles(add: Add, valid: readonly { key: string; dependsOn: string[] }[]): void {
  const indexOf = new Map(valid.map((subtask, index) => [subtask.key, index]));
  const deps = valid.map((subtask) =>
    subtask.dependsOn.flatMap((dep) => {
      const index = indexOf.get(dep);
      return index === undefined ? [] : [index];
    }),
  );
  const unmet = deps.map((list) => list.length);
  const dependents: number[][] = valid.map(() => []);
  deps.forEach((list, node) => {
    list.forEach((dep) => dependents[dep]?.push(node));
  });
  const ready = valid.flatMap((_, node) => (unmet[node] === 0 ? [node] : []));
  let removed = 0;
  for (let node = ready.pop(); node !== undefined; node = ready.pop()) {
    removed += 1;
    for (const next of dependents[node] ?? []) {
      unmet[next] = (unmet[next] ?? 0) - 1;
      if (unmet[next] === 0) {
        ready.push(next);
      }
    }
  }
  if (removed === valid.length) {
    return;
  }
  const stuck = (node: number): boolean => (unmet[node] ?? 0) > 0;
  valid.forEach((subtask, node) => {
    if (!stuck(node)) {
      return;
    }
    const reachesNode = (start: number): boolean => {
      const seen = new Set<number>();
      const stack = [start];
      for (let current = stack.pop(); current !== undefined; current = stack.pop()) {
        if (current === node) {
          return true;
        }
        if (!seen.has(current)) {
          seen.add(current);
          stack.push(...(deps[current] ?? []).filter(stuck));
        }
      }
      return false;
    };
    const position = (deps[node] ?? []).findIndex(reachesNode);
    if (position < 0) {
      return;
    }
    const depKey = valid[deps[node]?.[position] ?? -1]?.key ?? "";
    const field = subtask.dependsOn.indexOf(depKey);
    add(
      `subtasks[${String(node)}].depends_on[${String(field < 0 ? position : field)}]`,
      `\`${subtask.key}\` and \`${depKey}\` depend on each other, directly or through other subtasks: dependency cycle`,
    );
  });
}

/**
 * Whether making `key` depend on `candidate` would close a cycle: the dependency picker
 * disables such a choice. `plan` is the plan as currently edited.
 */
export function wouldCreateCycle(plan: PlanInput, key: string, candidate: string): boolean {
  if (key === candidate) {
    return true;
  }
  const dependsOf = new Map(plan.subtasks.map((subtask) => [subtask.key.trim(), subtask.depends_on.map((d) => d.trim())]));
  const seen = new Set<string>();
  const stack = [candidate];
  for (let current = stack.pop(); current !== undefined; current = stack.pop()) {
    if (current === key) {
      return true;
    }
    if (!seen.has(current)) {
      seen.add(current);
      stack.push(...(dependsOf.get(current) ?? []));
    }
  }
  return false;
}
