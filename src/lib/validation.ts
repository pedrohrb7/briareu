// Client-side mirror of spec 5.4 for instant form feedback. The core stays authoritative: it
// validates again, and its field errors use the same paths (`tasks[2].title`). Messages match
// crates/orquestra-core/src/orchestrator/validate.rs.

import type { FieldError } from "../bindings/FieldError";
import type { Limits } from "../bindings/Limits";
import type { NewOrchestration } from "../bindings/NewOrchestration";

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

/** Every problem with `input`, in field order; empty when acceptable. Repository checks are the core's. */
export function validateNewOrchestration(
  input: NewOrchestration,
  limits: Limits = DEFAULT_LIMITS,
): FieldError[] {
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

  text("goal", input.goal, limits.goal_max);
  if (input.repo_path.trim() === "") {
    add("repo_path", "must not be empty");
  }

  if (input.tasks.length === 0) {
    add("tasks", "needs at least one task");
  } else if (input.tasks.length > limits.tasks_max) {
    add("tasks", `has ${String(input.tasks.length)} tasks, at most ${String(limits.tasks_max)} are allowed`);
  }
  const firstWithTitle = new Map<string, number>();
  input.tasks.forEach((task, index) => {
    const field = `tasks[${String(index)}].title`;
    text(field, task.title, limits.title_max);
    const title = task.title.trim();
    if (title !== "") {
      const first = firstWithTitle.get(title);
      if (first === undefined) {
        firstWithTitle.set(title, index);
      } else {
        add(field, `is the same as the title of tasks[${String(first)}]; titles must be unique`);
      }
    }
    text(`tasks[${String(index)}].brief`, task.brief, limits.brief_max);
  });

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
